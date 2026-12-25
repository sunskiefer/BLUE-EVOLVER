//! CB-SPMP v3 exact projection core.
//!
//! Every 2x tick `[j − 1, j]` (tick coordinate `u ∈ [0, 1]`) is covered by one or more
//! **phase pieces**: polynomials `φ(u) = Σ c_k s^k`, `s = (u − a)/L`, on sub-intervals
//! `[a, a + L]` (cycles; they may run backwards: thru-zero). A tick is split into pieces
//! wherever the control laws have a breakpoint (sequencer step, envelope corner) and,
//! for stiff feedback, into equal sub-steps. The tick's 16 Legendre moments
//! `μ_d = ∫₀¹ P_d(2u − 1) · W(φ(u)) du` are computed by splitting every piece at every
//! waveform event (wrap, corner, pulse edge, hard-sync reset, folder kink) located on the
//! **true** phase polynomial, and integrating each smooth piece:
//!
//! * piecewise-polynomial waveforms (saw, triangle, pulse with polynomial width and PAM):
//!   in closed form ([`poly_piece`]: re-centred, even powers only; no quadrature);
//! * smooth waveforms (sine) and the folder between its kinks: 16-point Gauss–Legendre on
//!   sub-pieces of at most a quarter cycle (exact to degree 31).
//!
//! Every phase piece is a **Gauss–Legendre collocation polynomial** (7 stages, order 14,
//! symplectic): for an analytic frequency law the stage slopes are `ω` at the nodes
//! ([`PhaseClock`]); for coupled operators the stages solve the ODE ([`collocate`]).
//!
//! The moments feed [`V3Stream`]: a 32-tick continuous-time Kaiser–sinc kernel applied in
//! the Legendre basis (exact convolution of the continuous waveform with the kernel's
//! degree-15 projection), then a 255-tap Kaiser halfband to 1x. Both are designed for a
//! ≈ −200 dB stopband; [`V3Filter::gain`] is their exact amplitude response.

use crate::simd::MulAddFast;
use crate::{simd, IntraSamplePhase, TzSyncMode};
use std::f64::consts::{PI, TAU};

/// Legendre moments per tick.
pub const MOMENTS: usize = 16;
/// One tick's moments `μ_0 … μ_15`.
pub type Moments = [f64; MOMENTS];

/// Phase polynomial on the sub-interval `[a, a + 1/inv_l]` of a tick:
/// `φ(u) = Σ c[k] s^k`, `s = (u − a)·inv_l`, cycles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhasePoly {
    pub c: [f64; 8],
    pub a: f64,
    pub inv_l: f64,
}

impl Default for PhasePoly {
    fn default() -> Self {
        Self { c: [0.0; 8], a: 0.0, inv_l: 1.0 }
    }
}

impl PhasePoly {
    /// On the whole tick `[0, 1]`.
    pub fn unit(c: [f64; 8]) -> Self {
        Self { c, ..Self::default() }
    }
    #[inline]
    pub fn s(&self, u: f64) -> f64 {
        (u - self.a) * self.inv_l
    }
    /// The sub-interval this piece covers.
    pub fn domain(&self) -> (f64, f64) {
        (self.a, self.a + 1.0 / self.inv_l)
    }
    #[inline]
    pub fn eval(&self, u: f64) -> f64 {
        let s = self.s(u);
        self.c.iter().rev().fold(0.0, |acc, ck| acc.madd(s, *ck))
    }
    /// dφ/du (cycles per tick).
    #[inline]
    pub fn rate(&self, u: f64) -> f64 {
        let s = self.s(u);
        self.inv_l * (1..8).rev().fold(0.0_f64, |acc, k| acc.madd(s, k as f64 * self.c[k]))
    }
    /// Cubic Hermite interpolant of (value, d/du) at u = 0 and u = 1.
    pub fn hermite3(y0: f64, d0: f64, y1: f64, d1: f64) -> Self {
        let dy = y1 - y0;
        Self::unit([y0, d0, 3.0 * dy - 2.0 * d0 - d1, -2.0 * dy + d0 + d1, 0.0, 0.0, 0.0, 0.0])
    }

    /// Quintic Hermite interpolant of (φ, ω, dω/du) at u = 0 and u = 1.
    pub fn hermite(phi0: f64, w0: f64, a0: f64, phi1: f64, w1: f64, a1: f64) -> Self {
        let (c0, c1, c2) = (phi0, w0, 0.5 * a0);
        let d0 = phi1 - (c0 + c1 + c2);
        let d1 = w1 - (c1 + 2.0 * c2);
        let d2 = a1 - 2.0 * c2;
        Self::unit([
            c0,
            c1,
            c2,
            10.0 * d0 - 4.0 * d1 + 0.5 * d2,
            -15.0 * d0 + 7.0 * d1 - d2,
            6.0 * d0 - 3.0 * d1 + 0.5 * d2,
            0.0,
            0.0,
        ])
    }

    /// The v2.2 quartic `φ(v) = φ_mid + ω_mid v + α1 v²/2 + α2 v³/6 + α3 v⁴/24`, `v = u − ½`,
    /// re-expanded in `u`.
    pub fn from_stencil(p: &IntraSamplePhase) -> Self {
        let e = [p.phi_mid, p.w_mid, 0.5 * p.a1, p.a2 / 6.0, p.a3 / 24.0, 0.0, 0.0, 0.0];
        let mut c = [0.0; 8];
        c.copy_from_slice(&taylor_shift(&e, -0.5));
        c[0] = p.phi_start; // exact by construction; removes rounding drift
        Self::unit(c)
    }

    /// The degree-6 polynomial interpolating `f` (a function of the tick coordinate `u`) at
    /// the 7 Gauss–Legendre nodes of `[a, b]`, on that domain.
    pub fn interp(f: &dyn Fn(f64) -> f64, a: f64, b: f64) -> Self {
        let cl = colloc();
        let mut g = Self { c: [0.0; 8], a, inv_l: 1.0 / (b - a) };
        let fv: [f64; COLLOCATION_STAGES] = std::array::from_fn(|j| f(a + (b - a) * cl.c[j]));
        // ℓ_j = d/ds ∫₀^s ℓ_j; the mean goes in exactly (Σ_j ℓ_j = 1)
        let mean = fv.iter().sum::<f64>() / COLLOCATION_STAGES as f64;
        g.c[0] = mean;
        for j in 0..COLLOCATION_STAGES {
            let d = fv[j] - mean;
            for k in 0..7 {
                g.c[k] += d * cl.w[j][k + 1] * (k + 1) as f64;
            }
        }
        g
    }

    pub fn shifted(&self, offset: f64) -> Self {
        let mut s = *self;
        s.c[0] += offset;
        s
    }

    /// The same function re-expressed on the domain `(a, inv_l)` (a Taylor shift and a
    /// rescaling; exact in exact arithmetic, well conditioned when the new domain lies
    /// inside the old one).
    pub fn on_domain(&self, a: f64, inv_l: f64) -> Self {
        let m = (a - self.a) * self.inv_l;
        let r = self.inv_l / inv_l;
        // Taylor shift by `m` in place (no allocation), then the rescaling
        let mut c = self.c;
        for i in 0..8 {
            for j in (i..7).rev() {
                c[j] = m.madd(c[j + 1], c[j]);
            }
        }
        let mut rk = 1.0;
        for x in &mut c {
            *x *= rk;
            rk *= r;
        }
        Self { c, a, inv_l }
    }
}

// ------------------------------------------------------------------ Legendre, quadrature

/// `P_0(x) … P_15(x)` by the three-term recurrence.
#[inline]
pub fn legendre16(x: f64) -> Moments {
    let mut p = [0.0; MOMENTS];
    p[0] = 1.0;
    p[1] = x;
    for n in 1..MOMENTS - 1 {
        p[n + 1] = ((2 * n + 1) as f64 * x * p[n] - n as f64 * p[n - 1]) / (n + 1) as f64;
    }
    p
}

/// Gauss–Legendre nodes and weights on [−1, 1] (Newton on P_n).
pub fn gauss_legendre(n: usize) -> (Vec<f64>, Vec<f64>) {
    let mut xs = vec![0.0; n];
    let mut ws = vec![0.0; n];
    let pn = |x: f64| {
        let (mut p0, mut p1) = (1.0, x);
        for k in 2..=n {
            let p2 = ((2 * k - 1) as f64 * x * p1 - (k - 1) as f64 * p0) / k as f64;
            p0 = p1;
            p1 = p2;
        }
        (p1, n as f64 * (x * p1 - p0) / (x * x - 1.0))
    };
    for i in 0..n {
        let mut x = (PI * (i as f64 + 0.75) / (n as f64 + 0.5)).cos();
        for _ in 0..100 {
            let (p, dp) = pn(x);
            let dx = p / dp;
            x -= dx;
            if dx.abs() < 1e-16 {
                break;
            }
        }
        let (_, dp) = pn(x);
        xs[n - 1 - i] = x;
        ws[n - 1 - i] = 2.0 / ((1.0 - x * x) * dp * dp);
    }
    (xs, ws)
}

fn gl16() -> &'static (Vec<f64>, Vec<f64>) {
    static G: std::sync::OnceLock<(Vec<f64>, Vec<f64>)> = std::sync::OnceLock::new();
    G.get_or_init(|| gauss_legendre(16))
}

/// `μ_d += ∫_a^b P_d(2u − 1) f(u) du` by 16-point Gauss–Legendre (exact to degree 31).
#[inline]
fn gl_moments(mu: &mut Moments, a: f64, b: f64, f: &dyn Fn(f64) -> f64) {
    if b <= a {
        return;
    }
    let (xs, ws) = gl16();
    let (c, h) = (0.5 * (a + b), 0.5 * (b - a));
    let mut x = [0.0; 16];
    let mut wf = [0.0; 16];
    for i in 0..16 {
        let u = c + h * xs[i];
        x[i] = 2.0 * u - 1.0;
        wf[i] = h * ws[i] * f(u);
    }
    simd::legendre_accumulate(mu, &x, &wf);
}

// ------------------------------------------------------------------ root finding

/// Roots of `dg/du` in (a, b) where it changes sign (the turning points of g), found by
/// dense sampling and bisection, appended in increasing order to `out[*n..]` (the rate has
/// degree 6, so there are at most 6).
pub(crate) fn turning_points(g: &PhasePoly, a: f64, b: f64, out: &mut [f64; 9], n: &mut usize) {
    const N: usize = 32;
    if rate_has_fixed_sign(g, a, b) {
        return;
    }
    let mut u0 = a;
    let mut r0 = g.rate(a);
    for i in 1..=N {
        let u1 = a + (b - a) * i as f64 / N as f64;
        let r1 = g.rate(u1);
        if (r0 < 0.0 && r1 > 0.0) || (r0 > 0.0 && r1 < 0.0) {
            let (mut lo, mut hi, mut rlo) = (u0, u1, r0);
            for _ in 0..64 {
                let m = 0.5 * (lo + hi);
                let rm = g.rate(m);
                if (rm < 0.0) == (rlo < 0.0) {
                    lo = m;
                    rlo = rm;
                } else {
                    hi = m;
                }
                if hi - lo < 1e-16 {
                    break;
                }
            }
            if *n < out.len() - 1 {
                out[*n] = 0.5 * (lo + hi);
                *n += 1;
            }
        }
        u0 = u1;
        r0 = r1;
    }
}

/// Whether `dg/du` provably keeps one sign on `[a, b]`: the Bernstein coefficients of the
/// rate polynomial on that interval all share a sign (the polynomial lies in their convex
/// hull). A cheap exact test that lets almost every tick skip the turning-point search.
fn rate_has_fixed_sign(g: &PhasePoly, a: f64, b: f64) -> bool {
    // rate in s: r(s) = Σ_{k<7} (k+1) c_{k+1} s^k; on t ∈ [0, 1], s = sa + (sb − sa) t
    let (sa, sb) = (g.s(a), g.s(b));
    let mut r = [0.0; 7];
    for k in 0..7 {
        r[k] = (k + 1) as f64 * g.c[k + 1];
    }
    for i in 0..7 {
        for j in (i..6).rev() {
            r[j] = sa.madd(r[j + 1], r[j]);
        }
    }
    let d = sb - sa;
    let mut p = 1.0;
    for x in r.iter_mut() {
        *x *= p;
        p *= d;
    }
    // monomial -> Bernstein (degree 6): b_i = Σ_{k≤i} C(i,k)/C(6,k) m_k
    const C6: [f64; 7] = [1.0, 6.0, 15.0, 20.0, 15.0, 6.0, 1.0];
    let (mut pos, mut neg) = (true, true);
    for i in 0..7 {
        let mut bi = 0.0;
        let mut cik = 1.0; // C(i, k)
        for k in 0..=i {
            bi += cik / C6[k] * r[k];
            cik = cik * (i - k) as f64 / (k + 1) as f64;
        }
        pos &= bi > 0.0;
        neg &= bi < 0.0;
    }
    pos || neg
}

/// Solves `g(u) = target` on a monotone arc `[a, b]` that brackets it: Newton, safeguarded
/// by bisection.
pub(crate) fn solve_on_arc(g: &PhasePoly, target: f64, a: f64, b: f64) -> f64 {
    let (mut lo, mut hi) = (a, b);
    let inc = g.eval(b) >= g.eval(a);
    let mut u = 0.5 * (a + b);
    for _ in 0..60 {
        let f = g.eval(u) - target;
        if (f < 0.0) == inc { lo = u } else { hi = u }
        let r = g.rate(u);
        let mut next = if r != 0.0 { u - f / r } else { 0.5 * (lo + hi) };
        if !(next > lo && next < hi) {
            next = 0.5 * (lo + hi);
        }
        if (next - u).abs() < 1e-16 || hi - lo < 1e-16 {
            return next;
        }
        u = next;
    }
    u
}

/// All `u ∈ (a, b)` with `g(u) ∈ {n + off : n ∈ ℤ, off ∈ offsets}`, appended (unsorted).
fn level_crossings(g: &PhasePoly, a: f64, b: f64, offsets: &[f64], out: &mut Vec<f64>) {
    // fast exit: the Taylor expansion about the midpoint bounds the range of `g` on
    // `[a, b]` by `d_0 ± Σ_{k≥1} |d_k|·h^k`; most ticks of most voices hold no crossing,
    // and then the turning points (the roots of the degree-6 derivative) are not needed
    {
        let m = (0.5 * (a + b) - g.a) * g.inv_l;
        let h = 0.5 * (b - a) * g.inv_l;
        let mut d = g.c;
        for i in 0..8 {
            for j in (i..7).rev() {
                d[j] = m.madd(d[j + 1], d[j]);
            }
        }
        let (mut r, mut hk) = (0.0, 1.0);
        for dk in &d[1..] {
            hk *= h;
            r = dk.abs().madd(hk, r);
        }
        // a margin of a few roundings of the expansion keeps the bound conservative
        let pad = 8.0 * f64::EPSILON * (1.0 + d[0].abs() + r);
        let (lo, hi) = (d[0] - r - pad, d[0] + r + pad);
        if offsets.iter().all(|&off| (lo - off).floor() + 1.0 + off >= hi) {
            return;
        }
    }
    let mut cuts = [0.0; 9];
    cuts[0] = a;
    let mut n = 1;
    turning_points(g, a, b, &mut cuts, &mut n);
    cuts[n] = b;
    for w in cuts[..=n].windows(2) {
        let (ua, ub) = (w[0], w[1]);
        let (ga, gb) = (g.eval(ua), g.eval(ub));
        let (lo, hi) = (ga.min(gb), ga.max(gb));
        for &off in offsets {
            let mut n = (lo - off).ceil();
            while n + off < hi {
                let v = n + off;
                if v > lo {
                    out.push(solve_on_arc(g, v, ua, ub));
                }
                n += 1.0;
            }
        }
    }
}

// ------------------------------------------------------------------ waveforms

/// Waveform rendered by [`project_tick`].
#[derive(Clone, Copy, Debug)]
pub enum Shape {
    /// `2 frac(φ) − 1`.
    Saw,
    /// Rising −1 → 1 on `[0, s(u))`, falling on `[s(u), 1)`; the symmetry `s` is a
    /// polynomial in `u` (e.g. [`PhasePoly::interp`] of the control law).
    Triangle { sym: PhasePoly },
    /// Pulse high for `frac(φ) < d(u)`, times the PAM gain `a(u)`; `d` and `a` are
    /// polynomials in `u` (e.g. [`PhasePoly::hermite3`] of the control laws).
    /// `dc_balanced`: levels `2(1 − d), −2d` (zero mean); else `±1`.
    Pulse { duty: PhasePoly, pam: PhasePoly, dc_balanced: bool },
    /// `sin 2πφ`.
    Sine,
    /// `buchla259_fold_scalar(drive(u) · sin 2πφ + bias)`, drive linear across the tick.
    Folder { drive0: f64, drive1: f64, bias: f64 },
}

/// Max |dφ/du| over `[a, b]` (sampled).
fn max_rate(g: &PhasePoly, a: f64, b: f64) -> f64 {
    (0..=8).map(|i| g.rate(a + (b - a) * i as f64 / 8.0).abs()).fold(0.0, f64::max)
}

/// Moments of one tick of `shape` on the phase pieces `pieces` (covering `[0, 1]` in
/// order), with hard-sync events `(u, φ_init)` in time order: at each `u` the phase jumps
/// to `φ_init` and continues with the same velocity. Returns the moments and the phase at
/// `u = 1` after the resets (unwrapped).
pub fn project_tick(pieces: &[PhasePoly], shape: &Shape, sync: &[(f64, f64)]) -> (Moments, f64) {
    let mut mu = [0.0; MOMENTS];
    let mut offset = 0.0;
    let mut si = 0;
    for p in pieces {
        let (pa, pb) = p.domain();
        let mut seg = pa;
        let mut cur = p.shifted(offset);
        while si < sync.len() && sync[si].0 < pb {
            let (us, phi_init) = sync[si];
            si += 1;
            if us > seg {
                project_segment(&cur, shape, seg, us, &mut mu);
                seg = us;
            }
            offset = phi_init - p.eval(us);
            cur = p.shifted(offset);
        }
        project_segment(&cur, shape, seg, pb, &mut mu);
    }
    let last = pieces.last().expect("at least one piece");
    (mu, last.eval(last.domain().1) + offset)
}

fn project_segment(g: &PhasePoly, shape: &Shape, a: f64, b: f64, mu: &mut Moments) {
    if b - a <= 0.0 {
        return;
    }
    // controls on the piece's own domain
    let shape = match *shape {
        Shape::Pulse { duty, pam, dc_balanced } => {
            Shape::Pulse { duty: duty.on_domain(g.a, g.inv_l), pam: pam.on_domain(g.a, g.inv_l), dc_balanced }
        }
        Shape::Triangle { sym } => Shape::Triangle { sym: sym.on_domain(g.a, g.inv_l) },
        s => s,
    };
    BREAKS.with(|cell| {
    let mut br = cell.borrow_mut();
    br.clear();
    br.push(a);
    match shape {
        Shape::Saw => level_crossings(g, a, b, &[0.0], &mut br),
        Shape::Triangle { sym } => {
            level_crossings(g, a, b, &[0.0], &mut br);
            let mut psi = *g;
            for k in 0..8 {
                psi.c[k] -= sym.c[k];
            }
            level_crossings(&psi, a, b, &[0.0], &mut br);
        }
        Shape::Pulse { duty, .. } => {
            level_crossings(g, a, b, &[0.0], &mut br);
            let mut psi = *g;
            for k in 0..8 {
                psi.c[k] -= duty.c[k];
            }
            level_crossings(&psi, a, b, &[0.0], &mut br);
        }
        Shape::Sine => {}
        Shape::Folder { drive0, drive1, bias } => folder_kinks(g, drive0, drive1, bias, a, b, &mut br),
    }
    br.push(b);
    // unstable sort: no allocation (the stable one allocates a merge buffer)
    br.sort_unstable_by(f64::total_cmp);

    for w in br.windows(2) {
        let (pa, pb) = (w[0], w[1]);
        if pb <= pa {
            continue;
        }
        let m = 0.5 * (pa + pb);
        match shape {
            Shape::Saw => {
                // 2(φ − k) − 1
                let k = g.eval(m).floor();
                let mut f = g.c;
                f.iter_mut().for_each(|x| *x *= 2.0);
                f[0] -= 2.0 * k + 1.0;
                poly_piece(mu, pa, pb, &f, g.a, g.inv_l);
            }
            Shape::Triangle { sym } => {
                // between corners: (frac − ½·…) linear in φ over a polynomial symmetry,
                // a smooth rational function of u
                let pm = g.eval(m);
                let k = pm.floor();
                let rising = pm - k < sym.eval(m);
                smooth(mu, pa, pb, max_rate(g, pa, pb) + 1.0, &|u| {
                    let (x, s) = (g.eval(u) - k, sym.eval(u));
                    if rising { -1.0 + 2.0 * x / s } else { 1.0 - 2.0 * (x - s) / (1.0 - s) }
                });
            }
            Shape::Pulse { duty, pam, dc_balanced } => {
                let pm = g.eval(m);
                let high = pm - pm.floor() < duty.eval(m);
                // level(s) · a(s), level ∈ {2(1 − d), −2d, ±1}
                let mut lvl = [0.0; 8];
                match (high, dc_balanced) {
                    (true, true) => {
                        lvl = duty.c.map(|x| -2.0 * x);
                        lvl[0] += 2.0;
                    }
                    (false, true) => lvl = duty.c.map(|x| -2.0 * x),
                    (true, false) => lvl[0] = 1.0,
                    (false, false) => lvl[0] = -1.0,
                }
                let mut f = [0.0; 15];
                for (i, li) in lvl.iter().enumerate() {
                    for (j, aj) in pam.c.iter().enumerate() {
                        f[i + j] += li * aj;
                    }
                }
                poly_piece(mu, pa, pb, &f, g.a, g.inv_l);
            }
            Shape::Sine => {
                let n = ((max_rate(g, pa, pb) * (pb - pa) / 0.25).ceil() as usize).clamp(1, 512);
                let hs = (pb - pa) / n as f64;
                let (gx, gw) = gl16();
                for i in 0..n {
                    let (sa, sb) = (pa + i as f64 * hs, pa + (i + 1) as f64 * hs);
                    simd::sine_moments(mu, &g.c, g.a, g.inv_l, sa, sb, gx, gw);
                }
            }
            Shape::Folder { drive0, drive1, bias } => {
                smooth(mu, pa, pb, max_rate(g, pa, pb) * (1.0 + drive0.max(drive1)), &|u| {
                    let drive = drive0 + (drive1 - drive0) * u;
                    crate::buchla259_fold_scalar(drive.madd((TAU * g.eval(u)).sin(), bias))
                })
            }
        }
    }
    });
}

/// Adds to `mu` the moments of `w(u)·saw(φ(u))` on `[a, b]` for a polynomial weight `w`
/// (degree ≤ 7, e.g. a [`PhasePoly::interp`] of a slowly varying mix weight), **exactly**:
/// between the phase polynomial's wraps the integrand is the product of two degree-7
/// polynomials, a degree-14 polynomial integrated in closed form by [`poly_piece`].
pub fn project_saw_weighted_poly(g: &PhasePoly, a: f64, b: f64, w: &PhasePoly, mu: &mut Moments) {
    if b - a <= 0.0 {
        return;
    }
    let wd = w.on_domain(g.a, g.inv_l);
    BREAKS.with(|cell| {
        let mut br = cell.borrow_mut();
        br.clear();
        br.push(a);
        level_crossings(g, a, b, &[0.0], &mut br);
        br.push(b);
        br.sort_unstable_by(f64::total_cmp);
        for win in br.windows(2) {
            let (pa, pb) = (win[0], win[1]);
            if pb <= pa {
                continue;
            }
            let k = g.eval(0.5 * (pa + pb)).floor();
            let mut s = g.c.map(|x| 2.0 * x);
            s[0] -= 2.0 * k + 1.0;
            let mut f = [0.0; 15];
            for (i, si) in s.iter().enumerate() {
                for (j, wj) in wd.c.iter().enumerate() {
                    f[i + j] = si.madd(*wj, f[i + j]);
                }
            }
            poly_piece(mu, pa, pb, &f, g.a, g.inv_l);
        }
    });
}

/// Adds to `mu` the moments of the mix `Σ_m w_m(u)·saw(φ_m(u))` on `[a, b]` for phase and
/// weight polynomials that all share one domain, **exactly**: the breaks of every phase are
/// merged, and on each interval between them the mix is one polynomial of degree ≤ 14,
/// integrated by a single [`poly_piece`] (one moment pass for all the terms, where
/// [`project_saw_weighted_poly`] makes one per term).
pub fn project_saw_mix_poly(terms: &[(PhasePoly, PhasePoly)], a: f64, b: f64, mu: &mut Moments) {
    if b - a <= 0.0 || terms.is_empty() {
        return;
    }
    let (a0, il) = (terms[0].0.a, terms[0].0.inv_l);
    debug_assert!(terms.iter().all(|(g, w)| g.a == a0 && g.inv_l == il && w.a == a0 && w.inv_l == il));
    BREAKS.with(|cell| {
        let mut br = cell.borrow_mut();
        br.clear();
        br.push(a);
        for (g, _) in terms {
            level_crossings(g, a, b, &[0.0], &mut br);
        }
        br.push(b);
        br.sort_unstable_by(f64::total_cmp);
        for win in br.windows(2) {
            let (pa, pb) = (win[0], win[1]);
            if pb <= pa {
                continue;
            }
            let mid = 0.5 * (pa + pb);
            let mut f = [0.0; 15];
            for (g, w) in terms {
                let k = g.eval(mid).floor();
                let mut s = g.c.map(|x| 2.0 * x);
                s[0] -= 2.0 * k + 1.0;
                for (i, si) in s.iter().enumerate() {
                    for (j, wj) in w.c.iter().enumerate() {
                        f[i + j] = si.madd(*wj, f[i + j]);
                    }
                }
            }
            // trailing coefficients below the rounding of the integral (|s| ≤ 1 on the
            // domain, so each term moves a moment by at most its magnitude) are dropped:
            // slowly varying weights leave the top degrees at ~1e-30
            let scale = f.iter().fold(0.0_f64, |m, v| m + v.abs());
            let len = f.iter().rposition(|v| v.abs() > 1e-18 * scale).map_or(1, |i| i + 1);
            poly_piece(mu, pa, pb, &f[..len], a0, il);
        }
    });
}

thread_local! {
    /// Event times of the segment being projected (reused: no allocation per tick once it
    /// has grown to the largest segment seen).
    static BREAKS: std::cell::RefCell<Vec<f64>> = std::cell::RefCell::new(Vec::with_capacity(64));
    /// Leader crossings in [`sync_events`].
    static SYNC_CROSSINGS: std::cell::RefCell<Vec<f64>> = std::cell::RefCell::new(Vec::with_capacity(16));
}

/// `μ_d += ∫_a^b P_d(2u − 1) f(s(u)) du` for a polynomial `f(s) = Σ f[k] s^k`,
/// `s = (u − a0)·inv_l`, **exactly**: re-centred at the midpoint `m` (`u = m + v`,
/// `v ∈ [−h, h]`), `f` becomes `Σ f_k (s_m + inv_l·v)^k` and the product
/// `P_d(2m − 1 + 2v) · f` is a polynomial in `v` whose integral over `[−h, h]` keeps only
/// even powers: `Σ_k 2 c_{2k} h^{2k+1} / (2k + 1)` (EngineProofs: `poly_integral_symm`,
/// `integral_shift`, `taylor_shift`, `domain_scale`). No quadrature rule is involved.
pub fn poly_piece(mu: &mut Moments, a: f64, b: f64, f: &[f64], a0: f64, inv_l: f64) {
    if b <= a {
        return;
    }
    let len = f.len().min(MOMENTS);
    let (m, h) = (0.5 * (a + b), 0.5 * (b - a));
    // f in v: Taylor shift to the midpoint, then scale by inv_l^k
    let mut fv = [0.0; MOMENTS];
    fv[..len].copy_from_slice(&f[..len]);
    let sm = (m - a0) * inv_l;
    for i in 0..len {
        for j in (i..len - 1).rev() {
            fv[j] = sm.madd(fv[j + 1], fv[j]);
        }
    }
    let mut r = 1.0;
    for x in fv.iter_mut().take(len) {
        *x *= r;
        r *= inv_l;
    }
    simd::poly_moments(mu, 2.0 * m - 1.0, h, &fv, len);
}

/// Coefficients of `f(m + v)` in `v` (synthetic division / Horner).
pub fn taylor_shift(f: &[f64], m: f64) -> Vec<f64> {
    let mut c = f.to_vec();
    let n = c.len();
    for i in 0..n {
        for j in (i..n - 1).rev() {
            c[j] += m * c[j + 1];
        }
    }
    c
}

/// Gauss–Legendre on sub-pieces of at most a quarter cycle of the integrand's phase.
fn smooth(mu: &mut Moments, a: f64, b: f64, rate: f64, f: &dyn Fn(f64) -> f64) {
    let n = ((rate * (b - a) / 0.25).ceil() as usize).clamp(1, 512);
    let h = (b - a) / n as f64;
    for i in 0..n {
        gl_moments(mu, a + i as f64 * h, a + (i + 1) as f64 * h, f);
    }
}

/// x-levels at which `buchla259_fold_scalar(x)` has a kink (cell thresholds, cell clips at
/// ±3, final clip at |0.55·acc| = 3).
pub(crate) fn folder_levels() -> &'static [f64] {
    static L: std::sync::OnceLock<Vec<f64>> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        let mut v = Vec::new();
        for [threshold, slope, _] in crate::FOLDER_CELLS {
            for s in [1.0, -1.0] {
                v.push(s * threshold);
                v.push(s * (threshold + 3.0 / slope));
            }
        }
        // final clip: 0.55·acc(x) = ±3, acc as in buchla259_fold_scalar
        let clip = |u: f64| {
            let uc = u.clamp(-3.0, 3.0);
            let u2 = uc * uc;
            uc * (27.0 + u2) / (27.0 + 9.0 * u2)
        };
        let acc = |x: f64| {
            let mut a = 0.45 * x;
            for [threshold, slope, weight] in crate::FOLDER_CELLS {
                a += weight * (clip((x - threshold).max(0.0) * slope) + clip((x + threshold).min(0.0) * slope));
            }
            0.55 * a
        };
        let n = 400_000;
        for lvl in [3.0, -3.0] {
            let mut x0 = -20.0;
            let mut f0 = acc(x0) - lvl;
            for i in 1..=n {
                let x1 = -20.0 + 40.0 * i as f64 / n as f64;
                let f1 = acc(x1) - lvl;
                if (f0 < 0.0) != (f1 < 0.0) {
                    let (mut lo, mut hi) = (x0, x1);
                    for _ in 0..80 {
                        let m = 0.5 * (lo + hi);
                        if (acc(m) - lvl < 0.0) == (f0 < 0.0) { lo = m } else { hi = m }
                    }
                    v.push(0.5 * (lo + hi));
                }
                x0 = x1;
                f0 = f1;
            }
        }
        v.sort_by(f64::total_cmp);
        v
    })
}

/// Times in (a, b) where `drive·sin 2πφ(u) + bias` crosses a folder kink level.
fn folder_kinks(g: &PhasePoly, drive0: f64, drive1: f64, bias: f64, a: f64, b: f64, out: &mut Vec<f64>) {
    let drive = drive0.max(drive1);
    let x = |u: f64| (drive0 + (drive1 - drive0) * u).madd((TAU * g.eval(u)).sin(), bias);
    let n = ((max_rate(g, a, b) * (b - a) * 64.0).ceil() as usize).clamp(16, 4096);
    for &lvl in folder_levels() {
        if lvl.abs() > drive + bias.abs() + 1e-9 {
            continue;
        }
        let mut u0 = a;
        let mut f0 = x(a) - lvl;
        for i in 1..=n {
            let u1 = a + (b - a) * i as f64 / n as f64;
            let f1 = x(u1) - lvl;
            if (f0 < 0.0) != (f1 < 0.0) {
                let (mut lo, mut hi) = (u0, u1);
                for _ in 0..64 {
                    let m = 0.5 * (lo + hi);
                    if (x(m) - lvl < 0.0) == (f0 < 0.0) { lo = m } else { hi = m }
                    if hi - lo < 1e-16 {
                        break;
                    }
                }
                out.push(0.5 * (lo + hi));
            }
            u0 = u1;
            f0 = f1;
        }
    }
}


/// Hard-sync events of a leader (its phase pieces over the tick): every crossing of an
/// integer (a period boundary) strictly inside the tick, in time order;
/// `RisingEdgeOnly` keeps forward crossings only. Each event resets the follower to
/// `phi_init`.
pub fn sync_events(leader: &[PhasePoly], phi_init: f64, mode: TzSyncMode, out: &mut Vec<(f64, f64)>) {
    SYNC_CROSSINGS.with(|cell| {
        let mut c = cell.borrow_mut();
        for g in leader {
            let (a, b) = g.domain();
            c.clear();
            level_crossings(g, a, b, &[0.0], &mut c);
            c.sort_unstable_by(f64::total_cmp);
            for &u in c.iter() {
                if u > 0.0 && u < 1.0 && (mode == TzSyncMode::Bidirectional || g.rate(u) > 0.0) {
                    out.push((u, phi_init));
                }
            }
        }
    })
}

// ------------------------------------------------------------------ pieces and clocks

/// Splits the tick `[0, 1]` into `n_sub` equal sub-steps and at every control breakpoint
/// in `breaks` (tick coordinates; those outside `(0, 1)` are ignored).
pub fn spans(n_sub: usize, breaks: &[f64]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    spans_into(n_sub, breaks, &mut Vec::new(), &mut out);
    out
}

/// [`spans`] into `out`, with `cuts` as scratch: no allocation once both have grown to the
/// largest tick seen.
pub fn spans_into(n_sub: usize, breaks: &[f64], cuts: &mut Vec<f64>, out: &mut Vec<(f64, f64)>) {
    let n = n_sub.max(1);
    cuts.clear();
    cuts.extend((0..=n).map(|i| i as f64 / n as f64));
    cuts.extend(breaks.iter().copied().filter(|&b| b > 1e-12 && b < 1.0 - 1e-12));
    cuts.sort_unstable_by(f64::total_cmp);
    cuts.dedup_by(|x, y| (*x - *y).abs() < 1e-12);
    out.clear();
    out.extend(cuts.windows(2).map(|w| (w[0], w[1])));
}

/// Tracks a phase driven by an analytic frequency law `ω(t)` (cycles per tick, `t` in
/// ticks). Each piece is the Gauss–Legendre collocation polynomial of `φ' = ω`: its
/// derivative interpolates `ω` at the 7 Gauss nodes, so the phase increment over the piece
/// is 7-point Gauss quadrature of `ω` (exact for degree ≤ 13) and the polynomial is exact
/// whenever `ω` is a polynomial of degree ≤ 6. `ω` is only evaluated strictly inside each
/// piece, so a law that jumps at a breakpoint is integrated exactly on both sides.
#[derive(Clone, Copy, Debug, Default)]
pub struct PhaseClock {
    pub phi: f64,
    /// Kahan compensation of `phi`.
    pub comp: f64,
}

impl PhaseClock {
    /// Phase pieces over `spans` of the tick `[t0, t0 + 1]`.
    pub fn pieces(&mut self, t0: f64, spans: &[(f64, f64)], law: &dyn Fn(f64) -> f64) -> Vec<PhasePoly> {
        let mut out = Vec::with_capacity(spans.len());
        self.pieces_into(t0, spans, law, &mut out);
        out
    }

    /// [`Self::pieces`] into `out` (cleared first): no allocation once `out` has the capacity.
    pub fn pieces_into(&mut self, t0: f64, spans: &[(f64, f64)], law: &dyn Fn(f64) -> f64, out: &mut Vec<PhasePoly>) {
        let cl = colloc();
        out.clear();
        let mut phi = self.phi;
        for &(a, b) in spans {
            let l = b - a;
            let mut g = PhasePoly { c: [0.0; 8], a, inv_l: 1.0 / l };
            g.c[0] = phi;
            let k: [f64; COLLOCATION_STAGES] = std::array::from_fn(|j| law(t0 + a + l * cl.c[j]));
            slopes_to_poly(l, &k, &mut g.c);
            let inc: f64 = g.c[1..].iter().rev().sum();
            let yv = inc - self.comp;
            let t = phi + yv;
            self.comp = (t - phi) - yv;
            phi = t;
            out.push(g);
        }
        self.phi = phi.rem_euclid(1.0);
    }

    /// One piece over the whole tick.
    pub fn tick(&mut self, t0: f64, law: &dyn Fn(f64) -> f64) -> PhasePoly {
        let cl = colloc();
        let mut g = PhasePoly { c: [0.0; 8], a: 0.0, inv_l: 1.0 };
        g.c[0] = self.phi;
        let k: [f64; COLLOCATION_STAGES] = std::array::from_fn(|j| law(t0 + cl.c[j]));
        slopes_to_poly(1.0, &k, &mut g.c);
        let inc: f64 = g.c[1..].iter().rev().sum();
        let yv = inc - self.comp;
        let t = self.phi + yv;
        self.comp = (t - self.phi) - yv;
        self.phi = t.rem_euclid(1.0);
        g
    }
}

// ------------------------------------------------------------------ collocation

/// Number of Gauss–Legendre collocation stages per piece.
pub const COLLOCATION_STAGES: usize = 7;

pub(crate) struct Colloc {
    /// stage times on [0, 1]
    pub c: [f64; COLLOCATION_STAGES],
    /// `w[j][k]`: coefficient of `s^k` in `∫₀^s ℓ_j` (ℓ_j the Lagrange basis on `c`)
    pub w: [[f64; 8]; COLLOCATION_STAGES],
    /// `a[i][j] = ∫₀^{c_i} ℓ_j`
    pub a: [[f64; COLLOCATION_STAGES]; COLLOCATION_STAGES],
}

pub(crate) fn colloc() -> &'static Colloc {
    static C: std::sync::OnceLock<Colloc> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        let (xs, _) = gauss_legendre(COLLOCATION_STAGES);
        let mut c = [0.0; COLLOCATION_STAGES];
        for (ci, x) in c.iter_mut().zip(&xs) {
            *ci = 0.5 * (x + 1.0);
        }
        let mut w = [[0.0; 8]; COLLOCATION_STAGES];
        for j in 0..COLLOCATION_STAGES {
            // ℓ_j(s) = Π_{m≠j} (s − c_m)/(c_j − c_m), expanded in monomials
            let mut poly = vec![1.0];
            let mut den = 1.0;
            for m in 0..COLLOCATION_STAGES {
                if m != j {
                    let mut next = vec![0.0; poly.len() + 1];
                    for (k, pk) in poly.iter().enumerate() {
                        next[k + 1] += pk;
                        next[k] -= c[m] * pk;
                    }
                    poly = next;
                    den *= c[j] - c[m];
                }
            }
            for (k, pk) in poly.iter().enumerate() {
                w[j][k + 1] = pk / den / (k + 1) as f64;
            }
        }
        // ∫₀¹ ℓ_j is the Gauss weight; the monomial expansion carries ~1e-14 of rounding,
        // which would be a systematic error in every phase increment (a pitch error), so
        // pin the sum to the weight from the Newton-refined nodes (exact to rounding).
        let (_, gw) = gauss_legendre(COLLOCATION_STAGES);
        for j in 0..COLLOCATION_STAGES {
            let sum: f64 = w[j][1..].iter().sum();
            w[j][7] += 0.5 * gw[j] - sum;
        }
        // a_ij = ∫₀^{c_i} ℓ_j by Gauss quadrature of ℓ_j in product form (exact for its
        // degree 6, and free of the monomial expansion's cancellation)
        let (qx, qw) = gauss_legendre(8);
        let ell = |j: usize, s: f64| {
            let mut v = 1.0;
            for m in 0..COLLOCATION_STAGES {
                if m != j {
                    v *= (s - c[m]) / (c[j] - c[m]);
                }
            }
            v
        };
        let mut a = [[0.0; COLLOCATION_STAGES]; COLLOCATION_STAGES];
        for i in 0..COLLOCATION_STAGES {
            for j in 0..COLLOCATION_STAGES {
                a[i][j] = qx.iter().zip(&qw).map(|(x, wq)| 0.5 * c[i] * wq * ell(j, 0.5 * c[i] * (x + 1.0))).sum();
            }
        }
        Colloc { c, w, a }
    })
}

/// Carried state between consecutive collocation pieces: the previous piece (its
/// extrapolated slopes are the next piece's predictor) and the last Newton factorisation
/// (reused while the iteration still contracts fast).
#[derive(Clone, Debug)]
pub struct ColWarm<const N: usize> {
    prev: Option<[PhasePoly; N]>,
    /// Inverse Newton matrix by columns (rows padded to `simd::MV_LANES`); the first
    /// `inv_n` columns are valid (0: none built yet).
    inv: Box<[[f64; crate::simd::MV_LANES]; crate::simd::MV_LANES]>,
    inv_n: usize,
    inv_l: f64,
}

impl<const N: usize> Default for ColWarm<N> {
    fn default() -> Self {
        Self { prev: None, inv: Box::new([[0.0; crate::simd::MV_LANES]; crate::simd::MV_LANES]), inv_n: 0, inv_l: 0.0 }
    }
}

impl<const N: usize> ColWarm<N> {
    /// Forgets the last piece and the matrix, but keeps their memory.
    pub(crate) fn forget(&mut self) {
        (self.prev, self.inv_n) = (None, 0);
    }

    /// Re-express the carried piece in the next tick's local time (`u → u − 1`).
    pub(crate) fn next_tick(&mut self) {
        if let Some(p) = self.prev.as_mut() {
            for q in p.iter_mut() {
                q.a -= 1.0;
            }
        }
    }
}

/// One piece `[a, b]` of `dy/du = f(u, y)`, `y ∈ ℝᴺ`, by 7-stage Gauss–Legendre
/// collocation: the solution on the piece is the degree-7 polynomial
/// `y(s) = y₀ + L Σ_j K_j ∫₀^s ℓ_j`, `L = b − a`, with `y'(u_i) = f(u_i, y(u_i))` at the
/// Gauss nodes `u_i = a + L c_i`. It is of order 14 at the piece end, symplectic for
/// Hamiltonian fields, and its components **are** the piece's phase polynomials. Stage
/// equations by Newton's method (finite-difference Jacobian of `f`).
pub fn collocate<const N: usize>(f: &dyn Fn(f64, &[f64; N]) -> [f64; N], y0: [f64; N], a: f64, b: f64) -> [PhasePoly; N] {
    collocate_warm(f, y0, a, b, &mut ColWarm::default())
}

/// [`collocate`] continuing from `warm` (the previous piece must end where this one starts).
pub fn collocate_warm<const N: usize>(
    f: &dyn Fn(f64, &[f64; N]) -> [f64; N],
    y0: [f64; N],
    a: f64,
    b: f64,
    warm: &mut ColWarm<N>,
) -> [PhasePoly; N] {
    const S: usize = COLLOCATION_STAGES;
    let ns = N * S;
    let cl = colloc();
    let l = b - a;
    // all stage states at once. Σ_j a_ij = c_i exactly, so the mean slope enters as c_i·K̄
    // without the weights' rounding and the weights only see the variation K_j − K̄
    let stage_ys = |k: &[[f64; N]; S]| {
        let mut ys = [y0; S];
        for v in 0..N {
            let kbar = k.iter().map(|kj| kj[v]).sum::<f64>() / S as f64;
            let dk: [f64; S] = std::array::from_fn(|j| k[j][v] - kbar);
            for i in 0..S {
                let mut acc = cl.c[i] * kbar;
                for j in 0..S {
                    acc = cl.a[i][j].madd(dk[j], acc);
                }
                ys[i][v] = l.madd(acc, y0[v]);
            }
        }
        ys
    };
    // predictor: the previous piece's slopes extrapolated (order-7 continuation), or else
    // stage slopes along the initial tangent
    let mut k = [[0.0; N]; S];
    // extrapolate only from a piece at least a quarter as long as this one: a sliver piece
    // (a breakpoint a rounding error after a tick start) has a polynomial that means nothing
    // a whole piece away
    let usable = |p: &[PhasePoly; N]| p[0].inv_l * l <= 4.0;
    if let Some(p) = warm.prev.as_ref().filter(|p| usable(p)) {
        for i in 0..S {
            let u = a + l * cl.c[i];
            for v in 0..N {
                k[i][v] = p[v].rate(u);
            }
        }
    } else {
        let f0 = f(a, &y0);
        for i in 0..S {
            let yi: [f64; N] = std::array::from_fn(|v| (l * cl.c[i]).madd(f0[v], y0[v]));
            k[i] = f(a + l * cl.c[i], &yi);
        }
    }
    // Newton on the stage slopes. The matrix uses each stage's own Jacobian (exact Newton
    // matrix at the current iterate); it is reused while the iteration contracts fast and
    // rebuilt when it does not, so pieces where the field turns quickly still converge to
    // rounding instead of stalling at the iteration cap.
    let jac = |u: f64, y: &[f64; N]| {
        let mut jf = [[0.0; N]; N];
        for v in 0..N {
            let h = 1e-7 * (1.0 + y[v].abs());
            let (mut yp, mut yn) = (*y, *y);
            yp[v] += h;
            yn[v] -= h;
            let (fp, fm) = (f(u, &yp), f(u, &yn));
            for r in 0..N {
                jf[r][v] = (fp[r] - fm[r]) / (2.0 * h);
            }
        }
        jf
    };
    // the Newton matrix I − L·(A ⊗ J_i), factorised and inverted once per build, so that
    // every Newton step is one dense SIMD matrix–vector product. The matrix only steers the
    // correction; the converged slopes are fixed by the exact residual.
    // workspace on the stack (ns ≤ MV_LANES = 28): no allocation per rebuild
    const MV: usize = crate::simd::MV_LANES;
    let build = |k: &[[f64; N]; S], inv: &mut [[f64; MV]; MV]| {
        let ys = stage_ys(k);
        let js: [[[f64; N]; N]; S] = std::array::from_fn(|i| jac(a + l * cl.c[i], &ys[i]));
        let mut m = [0.0; MV * MV];
        for i in 0..S {
            for j in 0..S {
                let aij = l * cl.a[i][j];
                for r in 0..N {
                    for v in 0..N {
                        m[(N * i + r) * ns + N * j + v] =
                            (if i == j && r == v { 1.0 } else { 0.0 }) - js[i][r][v] * aij;
                    }
                }
            }
        }
        let mut piv = [0usize; MV];
        lu_factor(&mut m[..ns * ns], ns, &mut piv[..ns]);
        let mut e = [0.0; MV];
        for (c, col) in inv.iter_mut().take(ns).enumerate() {
            e[..ns].iter_mut().for_each(|x| *x = 0.0);
            e[c] = 1.0;
            lu_solve(&m[..ns * ns], &piv[..ns], &mut e[..ns], ns);
            col[..ns].copy_from_slice(&e[..ns]);
        }
    };
    assert!(N * S <= MV, "collocate: at most 4 components");
    let inv = &mut *warm.inv;
    if warm.inv_n != ns || (warm.inv_l - l).abs() > 1e-12 * l {
        build(&k, inv);
        warm.inv_n = ns;
    }
    let ysz = y0.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let mut g = [0.0; crate::simd::MV_LANES];
    let mut dg = [0.0; crate::simd::MV_LANES];
    let mut prev = f64::INFINITY;
    let mut prev_rho = f64::INFINITY;
    let mut restarted = false;
    let mut it = 0;
    // hard bound on the work per piece, restart included (typical pieces take about 3)
    let mut budget = NEWTON_MAX_ITERATIONS;
    while it < NEWTON_MAX_ITERATIONS && budget > 0 {
        budget -= 1;
        let ys = stage_ys(&k);
        for i in 0..S {
            let fy = f(a + l * cl.c[i], &ys[i]);
            for r in 0..N {
                g[N * i + r] = k[i][r] - fy[r];
            }
        }
        crate::simd::matvec_cols(&mut dg, &inv[..ns], &g[..ns]);
        let g = &dg;
        let (mut step, mut size) = (0.0_f64, 0.0_f64);
        for i in 0..S {
            for v in 0..N {
                k[i][v] -= g[N * i + v];
                // NaN-propagating maxima (`f64::max` drops a NaN operand)
                let (ga, ka) = (g[N * i + v].abs(), k[i][v].abs());
                step = if ga > step || ga.is_nan() { ga } else { step };
                size = if ka > size || ka.is_nan() { ka } else { size };
            }
        }
        // converged to rounding, or stalled at rounding level
        // converged: at rounding, or no longer contracting at the rounding floor of the
        // field evaluation (the floor scales with the state, not with the slopes)
        let floor = 1e-13 * (1.0 + size + ysz);
        // `tol`: a slope error of 4ε·(size + 1/64) per tick moves a piece's phase by under
        // 2ε·l cycles even where the slopes vanish (a stalled oscillator)
        let tol = 4.0 * f64::EPSILON * (size + 1.0 / 64.0);
        // linear contraction ρ (the worse of the last two ratios, so that one lucky small
        // step is not taken for convergence): the remaining error is below ρ/(1−ρ)·step
        // divergence (a predictor carried across a jump of the field, or a matrix from a
        // very different state): restart once from the cold tangent predictor with a fresh
        // matrix
        if !restarted && (!step.is_finite() || (it >= 2 && step > 4.0 * prev && step > floor)) {
            restarted = true;
            let f0 = f(a, &y0);
            for i in 0..S {
                let yi: [f64; N] = std::array::from_fn(|v| (l * cl.c[i]).madd(f0[v], y0[v]));
                k[i] = f(a + l * cl.c[i], &yi);
            }
            build(&k, inv);
            (prev, prev_rho, it) = (f64::INFINITY, f64::INFINITY, 0);
            continue;
        }
        let rho = (step / prev).max(prev_rho);
        if step <= tol || (it >= 2 && rho < 0.5 && rho / (1.0 - rho) * step <= tol) || (it >= 2 && step >= 0.5 * prev && step <= floor) {
            break;
        }
        // slow contraction: the matrix is stale (carried from an earlier piece) or the
        // field turns within the piece; refresh it at the current iterate
        if it >= 1 && step > 0.1 * prev && step > floor {
            build(&k, inv);
        }
        prev_rho = step / prev;
        prev = step;
        it += 1;
    }
    // a diverged solve (non-finite slopes) is handled by the caller (`OdeOsc` restores the
    // tick's start state); the predictor carried to the next piece is dropped with it
    let mut out = [PhasePoly { c: [0.0; 8], a, inv_l: 1.0 / l }; N];
    for v in 0..N {
        out[v].c[0] = y0[v];
        let kv: [f64; S] = std::array::from_fn(|j| k[j][v]);
        slopes_to_poly(l, &kv, &mut out[v].c);
    }
    warm.prev = Some(out);
    warm.inv_l = l;
    out
}

/// Newton iterations allowed per collocation piece, the restart included.
pub const NEWTON_MAX_ITERATIONS: usize = 64;

/// LU factorisation with partial pivoting, in place (row-major `n × n`); returns the pivots.
fn lu_factor(m: &mut [f64], n: usize, piv: &mut [usize]) {
    for col in 0..n {
        let p = (col..n).max_by(|&x, &y| m[x * n + col].abs().total_cmp(&m[y * n + col].abs())).unwrap();
        piv[col] = p;
        if p != col {
            for c in 0..n {
                m.swap(col * n + c, p * n + c);
            }
        }
        let d = m[col * n + col];
        for r in col + 1..n {
            let fct = m[r * n + col] / d;
            m[r * n + col] = fct;
            if fct != 0.0 {
                for c in col + 1..n {
                    m[r * n + c] -= fct * m[col * n + c];
                }
            }
        }
    }
}

/// Solves `LU x = b` in place.
fn lu_solve(m: &[f64], piv: &[usize], b: &mut [f64], n: usize) {
    // the factorisation swapped whole rows (multipliers included): permute first, then
    // forward-substitute with the unit lower factor
    for col in 0..n {
        b.swap(col, piv[col]);
    }
    for col in 0..n {
        let bc = b[col];
        for r in col + 1..n {
            b[r] -= m[r * n + col] * bc;
        }
    }
    for r in (0..n).rev() {
        let mut acc = b[r];
        for c in r + 1..n {
            acc -= m[r * n + c] * b[c];
        }
        b[r] = acc / m[r * n + r];
    }
}

/// Coefficients `c[1..8]` of `L Σ_j K_j ∫₀^s ℓ_j` for stage slopes `K_j`. The mean slope
/// is taken out first: `Σ_j ∫₀^s ℓ_j = s` exactly, so it contributes `L·K̄·s` with no
/// rounding, and the ill-conditioned monomial weights only see the variation `K_j − K̄`.
fn slopes_to_poly(l: f64, k: &[f64; COLLOCATION_STAGES], c: &mut [f64; 8]) {
    let cl = colloc();
    let kbar = k.iter().sum::<f64>() / COLLOCATION_STAGES as f64;
    c[1] += l * kbar;
    for j in 0..COLLOCATION_STAGES {
        let dk = l * (k[j] - kbar);
        if dk != 0.0 {
            for p in 1..8 {
                c[p] = dk.madd(cl.w[j][p], c[p]);
            }
        }
    }
}

/// An oscillator network given by its ODE `dy/dt = f(t, y)` (`t` in ticks): self-FM with
/// inertia, cross-FM rings, FM stacks. Each tick is integrated piece by piece with
/// [`collocate`]; the components flagged in `phases` are phases (wrapped to `[0, 1)` at
/// each tick end, which leaves `f` unchanged because it is 1-periodic in them).
#[derive(Clone, Debug)]
pub struct OdeOsc<const N: usize> {
    pub y: [f64; N],
    pub phases: [bool; N],
    /// Kahan compensation of `y` (the increments are summed compensated).
    pub comp: [f64; N],
    /// Defect control (`false` disables it): each span is split into `2^level` equal
    /// pieces, and `level` follows the pieces' collocation defects (see `DEFECT_BOUND`).
    pub adaptive: bool,
    /// Current split level: `2^level` pieces per span (read it with [`Self::level`]).
    level: u32,
    /// Cap on `level` (default [`Self::DEFAULT_MAX_LEVEL`]): the worst-case work per span is
    /// `2^max_level` pieces of at most [`NEWTON_MAX_ITERATIONS`] Newton steps each. Lower it
    /// to bound the CPU of a voice at some cost in accuracy on stiff (chaotic) networks.
    pub max_level: u32,
    /// Ticks on which the solve failed (non-finite state) and the voice was restored.
    pub recoveries: u64,
    /// `2^level`, from `v3_next_level` (at most 4096).
    pieces: usize,
    warm: ColWarm<N>,
    fine: Vec<[PhasePoly; N]>,
}

impl<const N: usize> OdeOsc<N> {
    /// Default cap on the split level. The shootout's stiffest network (case 4) settles at
    /// level 3; 4 leaves one level of headroom at 16 pieces per span.
    pub const DEFAULT_MAX_LEVEL: u32 = 4;

    /// Current split level: `2^level` pieces per span.
    pub fn level(&self) -> u32 {
        self.level
    }

    pub fn new(y: [f64; N], phases: [bool; N]) -> Self {
        Self {
            y,
            phases,
            comp: [0.0; N],
            adaptive: true,
            level: 0,
            max_level: Self::DEFAULT_MAX_LEVEL,
            recoveries: 0,
            pieces: 1,
            warm: ColWarm::default(),
            fine: Vec::with_capacity(1 << Self::DEFAULT_MAX_LEVEL),
        }
    }
}

impl<const N: usize> OdeOsc<N> {
    /// The bound on a phase component's collocation defect `|u'(b) − f(b, u(b))|` (cycles
    /// per tick), in units of `ε·(|φ'| + 1/64)`, the rounding of the slope itself (cf.
    /// Newton's `tol`). The defect is O(l^7) while the end value Gauss collocation hands to
    /// the next piece is accurate to O(l^14), so a defect `1600 ε` above the slope's rounding
    /// still means an end-value error near rounding; the bound is where a chaotic network
    /// (case 4) stops gaining much from finer pieces (300 ε gains about 2 dB at more CPU).
    pub const DEFECT_BOUND: f64 = 1600.0;


    /// The pieces of the tick `[t0, t0 + 1]` over `spans` (each span split further into
    /// `2^level` pieces), one array of `N` component polynomials per piece.
    pub fn tick(&mut self, t0: f64, spans: &[(f64, f64)], f: &dyn Fn(f64, &[f64; N]) -> [f64; N]) -> Vec<[PhasePoly; N]> {
        let mut out = Vec::with_capacity(spans.len());
        self.tick_into(t0, spans, f, &mut out);
        out
    }

    /// [`Self::tick`] into `out` (cleared first): no allocation once `out` holds as many
    /// spans as the largest tick seen.
    ///
    /// If the solve fails (a non-finite state, e.g. from a field that returned NaN), the
    /// tick is redone once from a cold start; if that fails too, the voice keeps its state
    /// from the start of the tick and outputs it held for this tick, so one bad tick never
    /// leaves the voice stuck at NaN.
    pub fn tick_into(&mut self, t0: f64, spans: &[(f64, f64)], f: &dyn Fn(f64, &[f64; N]) -> [f64; N], out: &mut Vec<[PhasePoly; N]>) {
        let (y0, comp0) = (self.y, self.comp);
        for attempt in 0..2 {
            if let Some(excess) = self.solve_tick(t0, spans, f, out) {
                if self.adaptive {
                    // IEEE comparisons: a NaN excess sets neither flag
                    let (finer, coarser) = (excess > 1.0, excess < 0.001953125);
                    (self.level, self.pieces) = crate::verify_targets::v3_next_level(self.level, self.max_level, finer, coarser);
                }
                self.warm.next_tick();
                return;
            }
            // failed: restore and retry cold (fresh predictor and Newton matrix)
            self.recoveries += 1;
            (self.y, self.comp) = (y0, comp0);
            self.warm = ColWarm::default();
            let _ = attempt;
        }
        // still failing: hold the state for this tick
        out.clear();
        for &(a, b) in spans {
            let mut hold = [PhasePoly { c: [0.0; 8], a, inv_l: 1.0 / (b - a) }; N];
            for v in 0..N {
                hold[v].c[0] = y0[v];
            }
            out.push(hold);
        }
    }

    /// One attempt at the tick: the pieces into `out`, and the worst defect excess, or
    /// `None` if the state went non-finite.
    fn solve_tick(&mut self, t0: f64, spans: &[(f64, f64)], f: &dyn Fn(f64, &[f64; N]) -> [f64; N], out: &mut Vec<[PhasePoly; N]>) -> Option<f64> {
        // the worst piece's defect, in units of its rounding level
        let mut excess = 0.0_f64;
        out.clear();
        let mut fine = std::mem::take(&mut self.fine);
        let cl = colloc();
        for &(a, b) in spans {
            // equal pieces, a power of two per span, so that the piece length (and with it
            // the Newton matrix) stays the same from tick to tick
            let m = self.pieces;
            let y_start = self.y;
            fine.clear();
            for i in 0..m {
                let lo = if i == 0 { a } else { a + (b - a) * i as f64 / m as f64 };
                let hi = if i + 1 == m { b } else { a + (b - a) * (i + 1) as f64 / m as f64 };
                let ft = |u: f64, y: &[f64; N]| f(t0 + u, y);
                let p = collocate_warm(&ft, self.y, lo, hi, &mut self.warm);
                if self.adaptive {
                    // the defect u'(b) − f(b, u(b)) of the collocation polynomial, O(l^7)
                    let yb: [f64; N] = std::array::from_fn(|v| p[v].eval(hi));
                    let fb = ft(hi, &yb);
                    for v in (0..N).filter(|&v| self.phases[v]) {
                        let rate = p[v].rate(hi);
                        let bound = Self::DEFECT_BOUND * f64::EPSILON * (rate.abs() + 1.0 / 64.0);
                        let x = (rate - fb[v]).abs() / bound;
                        excess = if x > excess || x.is_nan() { x } else { excess };
                    }
                }
                for v in 0..N {
                    // increment = Σ_{k≥1} c_k (s = 1), added compensated
                    let inc: f64 = p[v].c[1..].iter().rev().sum();
                    let yv = inc - self.comp[v];
                    let t = self.y[v] + yv;
                    self.comp[v] = (t - self.y[v]) - yv;
                    self.y[v] = t;
                }
                fine.push(p);
            }
            if !self.y.iter().all(|v| v.is_finite()) || excess.is_nan() {
                self.fine = fine;
                return None;
            }
            if m == 1 {
                out.push(fine[0]);
            } else {
                // the output keeps one piece per span: the degree-7 polynomial whose slope
                // interpolates the fine solution's at the span's 7 Gauss nodes (the form of a
                // collocation polynomial, accurate to the fine solution at O(l^8) inside the
                // span and O(l^14) at its end). The fine pieces carry the trajectory; the
                // moments see as many pieces as without the split.
                let l = b - a;
                let mut po = [PhasePoly { c: [0.0; 8], a, inv_l: 1.0 / l }; N];
                for v in 0..N {
                    let kv: [f64; COLLOCATION_STAGES] = std::array::from_fn(|j| {
                        let u = a + l * cl.c[j];
                        let q = (((u - a) / l * m as f64) as usize).min(m - 1);
                        fine[q][v].rate(u)
                    });
                    po[v].c[0] = y_start[v];
                    slopes_to_poly(l, &kv, &mut po[v].c);
                }
                out.push(po);
            }
        }
        for v in 0..N {
            if self.phases[v] {
                self.y[v] = self.y[v].rem_euclid(1.0);
            }
        }
        self.fine = fine;
        // the split for the next tick (`v3_next_level`, proved in anneal/v3_next_level): finer
        // while any defect is above its bound, coarser when halving the pieces (which
        // multiplies the O(l^7) defect by about 2^7) would still leave it under a quarter of
        // the bound, never above `max_level`
        Some(excess)
    }
}

// ------------------------------------------------------------------ v3 filter chain

/// Ring length in ticks.
pub const RING_TICKS: usize = 32;
/// Halfband taps.
pub const HB_TAPS: usize = 255;

/// The v3 projection kernel and halfband.
///
/// The kernel is the continuous Kaiser-windowed sinc `h(τ)`, `τ ∈ [0, 32]` ticks, cut-off
/// 0.5 cycles/tick, β = 21. Its piece over each tick is expanded in Legendre polynomials,
/// `h(m + 1 − u) = Σ_d B[m][d] P_d(2u − 1)`, `B[m][d] = (2d + 1)∫₀¹ h(m + 1 − u) P_d(2u − 1) du`,
/// so that `y[n] = ∫ h(n − t) x(t) dt = Σ_m Σ_d B[m][d] μ_d^{(n − m)}` exactly up to the
/// expansion's truncation at degree 15 (below 1e-13 here). The halfband is a 255-tap
/// Kaiser (β = 21) half-band FIR.
#[derive(Clone, Debug)]
pub struct V3Filter {
    pub b: Vec<Moments>,
    pub hb: Vec<f64>,
}

impl Default for V3Filter {
    fn default() -> Self {
        Self::new()
    }
}

impl V3Filter {
    pub const RING_BETA: f64 = 21.0;
    pub const RING_FC: f64 = 0.5;
    pub const HB_BETA: f64 = 21.0;

    pub fn kernel(tau: f64) -> f64 {
        let half = RING_TICKS as f64 / 2.0;
        let x = tau - half;
        let r = (x / half).clamp(-1.0, 1.0);
        let win = crate::bessel_i0(Self::RING_BETA * (1.0 - r * r).max(0.0).sqrt()) / crate::bessel_i0(Self::RING_BETA);
        let z = 2.0 * Self::RING_FC * x;
        let sinc = if z.abs() < 1e-12 { 1.0 } else { (PI * z).sin() / (PI * z) };
        2.0 * Self::RING_FC * sinc * win
    }

    pub fn new() -> Self {
        let (xs, ws) = gauss_legendre(48);
        let mut b = vec![[0.0; MOMENTS]; RING_TICKS];
        for (m, bm) in b.iter_mut().enumerate() {
            for (x, w) in xs.iter().zip(&ws) {
                let u = 0.5 * (x + 1.0);
                let h = Self::kernel(m as f64 + 1.0 - u);
                let p = legendre16(*x);
                for d in 0..MOMENTS {
                    bm[d] += (2 * d + 1) as f64 * 0.5 * w * h * p[d];
                }
            }
        }
        let dc: f64 = b.iter().map(|bm| bm[0]).sum();
        for bm in &mut b {
            for x in bm.iter_mut() {
                *x /= dc;
            }
        }
        let c = (HB_TAPS - 1) / 2;
        let i0b = crate::bessel_i0(Self::HB_BETA);
        let mut hb: Vec<f64> = (0..HB_TAPS)
            .map(|i| {
                let k = i as f64 - c as f64;
                let r = k / (c as f64 + 1.0);
                let win = crate::bessel_i0(Self::HB_BETA * (1.0 - r * r).max(0.0).sqrt()) / i0b;
                let z = 0.5 * k;
                let ki = i as i64 - c as i64;
                let sinc = if ki == 0 { 1.0 } else if ki % 2 == 0 { 0.0 } else { (PI * z).sin() / (PI * z) };
                0.5 * sinc * win
            })
            .collect();
        let s: f64 = hb.iter().sum();
        hb.iter_mut().for_each(|x| *x /= s);
        Self { b, hb }
    }

    /// Ring response to `e^{2πiθt}` (θ in cycles per tick), complex.
    pub fn ring_response(&self, theta: f64) -> (f64, f64) {
        let (xs, ws) = gl16_wide();
        let mut md = [(0.0, 0.0); MOMENTS];
        for (x, w) in xs.iter().zip(ws) {
            let u = 0.5 * (x + 1.0);
            let p = legendre16(*x);
            let (s, c) = (TAU * theta * u).sin_cos();
            for d in 0..MOMENTS {
                md[d].0 += 0.5 * w * p[d] * c;
                md[d].1 += 0.5 * w * p[d] * s;
            }
        }
        let (mut rr, mut ri) = (0.0, 0.0);
        for (m, bm) in self.b.iter().enumerate() {
            let (mut sr, mut si) = (0.0, 0.0);
            for d in 0..MOMENTS {
                sr += bm[d] * md[d].0;
                si += bm[d] * md[d].1;
            }
            let (s, c) = (-TAU * theta * (m as f64 + 1.0)).sin_cos();
            rr += sr * c - si * s;
            ri += sr * s + si * c;
        }
        (rr, ri)
    }

    /// Halfband response at θ cycles per 2x tick, complex.
    pub fn hb_response(&self, theta: f64) -> (f64, f64) {
        let (mut hr, mut hi) = (0.0, 0.0);
        for (i, h) in self.hb.iter().enumerate() {
            let (s, c) = (-TAU * theta * i as f64).sin_cos();
            hr += h * c;
            hi += h * s;
        }
        (hr, hi)
    }

    /// Amplitude response of ring + halfband to a tone of θ cycles per 2x tick.
    pub fn gain(&self, theta: f64) -> f64 {
        let (rr, ri) = self.ring_response(theta);
        let (hr, hi) = self.hb_response(theta);
        (rr * rr + ri * ri).sqrt() * (hr * hr + hi * hi).sqrt()
    }
}

fn gl16_wide() -> &'static (Vec<f64>, Vec<f64>) {
    static G: std::sync::OnceLock<(Vec<f64>, Vec<f64>)> = std::sync::OnceLock::new();
    G.get_or_init(|| gauss_legendre(64))
}

/// Streaming state of the v3 filter chain for one voice.
#[derive(Clone, Debug)]
pub struct V3Stream {
    mom: Vec<Moments>,
    pos: usize,
    y: Vec<f64>,
    ypos: usize,
    odd: bool,
}

impl Default for V3Stream {
    fn default() -> Self {
        Self { mom: vec![[0.0; MOMENTS]; RING_TICKS], pos: 0, y: vec![0.0; 256], ypos: 0, odd: false }
    }
}

impl V3Stream {
    /// Pushes one tick's moments; every second tick returns a 1x output sample.
    pub fn push(&mut self, f: &V3Filter, mu: &Moments) -> Option<f64> {
        self.mom[self.pos] = *mu;
        let r = crate::simd::ring_dot(&f.b, &self.mom, self.pos);
        self.pos = (self.pos + 1) % RING_TICKS;
        self.y[self.ypos] = r;
        self.ypos = (self.ypos + 1) & 255;
        self.odd = !self.odd;
        if self.odd {
            return None;
        }
        let c = (HB_TAPS - 1) / 2;
        // the symmetric taps c − k, c + k (anneal/v3_hb_pair), folded into this voice's
        // single 256-entry history
        let tap = |k: usize| {
            let (lo, hi) = crate::verify_targets::v3_hb_pair(self.ypos, k);
            (self.y[lo & 255], self.y[hi & 255])
        };
        let mut acc = f.hb[c] * tap(0).0;
        for k in (1..=c).step_by(2) {
            let (lo, hi) = tap(k);
            acc = f.hb[c - k].madd(lo + hi, acc);
        }
        Some(acc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng(seed: &mut u64) -> f64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 11) as f64 / (1u64 << 53) as f64
    }

    /// EngineProofs `hermite_interpolates`, on the f64 code.
    #[test]
    fn hermite_matches_theorem() {
        let g = PhasePoly::hermite(0.3, 0.7, -0.4, 1.9, 1.3, 0.25);
        let acc = |u: f64| (2..8).map(|k| (k * (k - 1)) as f64 * g.c[k] * u.powi(k as i32 - 2)).sum::<f64>();
        for (got, want) in [
            (g.eval(0.0), 0.3), (g.rate(0.0), 0.7), (acc(0.0), -0.4),
            (g.eval(1.0), 1.9), (g.rate(1.0), 1.3), (acc(1.0), 0.25),
        ] {
            assert!((got - want).abs() < 1e-13, "{got} vs {want}");
        }
    }

    /// EngineProofs `stencil_taylor_shift` + `phi_mid_exact`, on the f64 code.
    #[test]
    fn stencil_poly_is_continuous() {
        let mut st = crate::C2PhaseState::default();
        st.seed(0.0, 0.01);
        let mut prev_end: Option<f64> = None;
        for j in 0..400 {
            let w = 0.01 + 0.2 * (0.05 * j as f64).sin();
            let p = st.step(w);
            let g = PhasePoly::from_stencil(&p);
            let end = g.eval(1.0);
            let d = ((end - p.phi_end + 0.5).rem_euclid(1.0) - 0.5).abs();
            assert!(d < 1e-12, "tick {j}: poly end {end} vs stencil end {}", p.phi_end);
            if let Some(pe) = prev_end {
                let d = ((g.eval(0.0) - pe + 0.5).rem_euclid(1.0) - 0.5).abs();
                assert!(d < 1e-12, "tick {j}: start {} vs previous end {pe}", g.eval(0.0));
            }
            prev_end = Some(end);
        }
    }

    /// The closed-form piece integral (with a sub-interval domain) agrees with 16-point
    /// Gauss–Legendre, exact to degree 31, on random polynomials, domains and pieces.
    #[test]
    fn poly_piece_matches_gauss() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..2000 {
            let f: Vec<f64> = (0..8).map(|_| 4.0 * rng(&mut seed) - 2.0).collect();
            let (x, y) = (rng(&mut seed), rng(&mut seed));
            let (a, b) = (x.min(y), x.max(y));
            let a0 = a - 0.2 * rng(&mut seed);
            let inv_l = 1.0 / (b - a0 + 0.3 * rng(&mut seed));
            let (mut m1, mut m2) = ([0.0; MOMENTS], [0.0; MOMENTS]);
            poly_piece(&mut m1, a, b, &f, a0, inv_l);
            gl_moments(&mut m2, a, b, &|u| {
                let s = (u - a0) * inv_l;
                f.iter().rev().fold(0.0, |acc, c| acc * s + c)
            });
            for d in 0..MOMENTS {
                assert!((m1[d] - m2[d]).abs() < 1e-12, "d {d}: {} vs {}", m1[d], m2[d]);
            }
        }
    }

    /// The one-pass mix projection equals the sum of the per-term projections.
    #[test]
    fn saw_mix_matches_terms() {
        let mut seed = 0x0fed_cba9_8765_4321_u64;
        for _ in 0..300 {
            let mut terms = Vec::new();
            for _ in 0..2 {
                let g = PhasePoly::unit(std::array::from_fn(|k| if k < 4 { 3.0 * rng(&mut seed) - 1.5 } else { 0.2 * rng(&mut seed) - 0.1 }));
                let p = rng(&mut seed);
                let w = PhasePoly::interp(&|u: f64| 0.5 + 0.4 * (3.0 * u + p).sin(), 0.0, 1.0);
                terms.push((g, w));
            }
            let (x, y) = (rng(&mut seed), rng(&mut seed));
            let (a, b) = (x.min(y), x.max(y));
            let mut m1 = [0.0; MOMENTS];
            project_saw_mix_poly(&terms, a, b, &mut m1);
            let mut m2 = [0.0; MOMENTS];
            for (g, w) in &terms {
                project_saw_weighted_poly(g, a, b, w, &mut m2);
            }
            for d in 0..MOMENTS {
                assert!((m1[d] - m2[d]).abs() < 1e-12, "d {d}: {} vs {}", m1[d], m2[d]);
            }
        }
    }

    /// The exact weighted saw agrees with Gauss–Legendre on its pieces between wraps.
    #[test]
    fn weighted_saw_matches_gauss() {
        let mut seed = 0x1234_5678_9abc_def1_u64;
        for _ in 0..300 {
            let g = PhasePoly::unit(std::array::from_fn(|k| if k < 4 { 3.0 * rng(&mut seed) - 1.5 } else { 0.2 * rng(&mut seed) - 0.1 }));
            let w = PhasePoly::interp(&|u: f64| 0.5 + 0.4 * (3.0 * u).sin(), 0.0, 1.0);
            let (x, y) = (rng(&mut seed), rng(&mut seed));
            let (a, b) = (x.min(y), x.max(y));
            let mut m1 = [0.0; MOMENTS];
            project_saw_weighted_poly(&g, a, b, &w, &mut m1);
            let mut br = vec![a];
            level_crossings(&g, a, b, &[0.0], &mut br);
            br.push(b);
            br.sort_by(f64::total_cmp);
            let mut m2 = [0.0; MOMENTS];
            for s in br.windows(2) {
                let k = g.eval(0.5 * (s[0] + s[1])).floor();
                gl_moments(&mut m2, s[0], s[1], &|u| w.eval(u) * (2.0 * (g.eval(u) - k) - 1.0));
            }
            for d in 0..MOMENTS {
                assert!((m1[d] - m2[d]).abs() < 1e-12, "d {d}: {} vs {}", m1[d], m2[d]);
            }
        }
    }

    /// `on_domain` re-expresses the same function.
    #[test]
    fn on_domain_is_the_same_function() {
        let g = PhasePoly::unit([0.1, 0.9, -0.3, 0.2, 0.05, -0.02, 0.01, 0.003]);
        let h = g.on_domain(0.25, 1.0 / 0.4);
        for i in 0..=20 {
            let u = 0.25 + 0.4 * i as f64 / 20.0;
            assert!((g.eval(u) - h.eval(u)).abs() < 1e-14 && (g.rate(u) - h.rate(u)).abs() < 1e-13);
        }
    }

    /// The clock's collocation polynomial is exact for a polynomial law of degree ≤ 6,
    /// on whole ticks and across breakpoints.
    #[test]
    fn clock_is_exact_for_polynomial_laws() {
        let w = |t: f64| 0.01 + 0.02 * t - 0.003 * t * t + 1e-4 * t.powi(6);
        let big_w = |t: f64| 0.01 * t + 0.01 * t * t - 0.001 * t.powi(3) + 1e-4 * t.powi(7) / 7.0;
        let mut clk = PhaseClock::default();
        let sp = spans(3, &[0.37]);
        for j in 0..5 {
            let t0 = j as f64 * 0.5;
            let start = clk.phi;
            for g in clk.pieces(t0, &sp, &w) {
                let (a, b) = g.domain();
                for u in [a, 0.5 * (a + b), b] {
                    let want = start + big_w(t0 + u) - big_w(t0);
                    assert!((g.eval(u) - want).abs() < 1e-13, "{} vs {want}", g.eval(u));
                    assert!((g.rate(u) - w(t0 + u)).abs() < 1e-12);
                }
            }
        }
    }

    /// Collocation of the cross-FM ODE, 2 sub-steps per tick, vs fine RK4.
    #[test]
    fn cross_pair_matches_fine_rk4() {
        let (wa, wb, ba, bb) = (0.0055, 0.0082, 0.05, 0.0425);
        let f = |_t: f64, y: &[f64; 2]| [wa + ba * (TAU * y[1]).sin(), wb + bb * (TAU * y[0]).sin()];
        let mut osc = OdeOsc::new([0.0, 0.0], [false, false]);
        let sp = spans(2, &[]);
        let (mut a, mut b) = (0.0_f64, 0.0_f64);
        let n = 1000;
        let h = 1.0 / n as f64;
        for t in 0..2000 {
            let p = osc.tick(t as f64, &sp, &f);
            let last = p.last().unwrap();
            for _ in 0..n {
                let rhs = |a: f64, b: f64| (wa + ba * (TAU * b).sin(), wb + bb * (TAU * a).sin());
                let k1 = rhs(a, b);
                let k2 = rhs(a + 0.5 * h * k1.0, b + 0.5 * h * k1.1);
                let k3 = rhs(a + 0.5 * h * k2.0, b + 0.5 * h * k2.1);
                let k4 = rhs(a + h * k3.0, b + h * k3.1);
                a += h / 6.0 * (k1.0 + 2.0 * k2.0 + 2.0 * k3.0 + k4.0);
                b += h / 6.0 * (k1.1 + 2.0 * k2.1 + 2.0 * k3.1 + k4.1);
            }
            let (ea, eb) = (last[0].eval(1.0), last[1].eval(1.0));
            assert!((ea - a).abs() < 1e-10 && (eb - b).abs() < 1e-10, "tick {t}: {:?} vs {:?}", (ea, eb), (a, b));
        }
    }

    /// The filter chain meets its design: unit DC gain, flat to ±1e-3 dB in the audio band
    /// (the rest is divided out), ring stopband (everything that aliases into the band at
    /// the 2x rate) and halfband stopband below −190 dB.
    /// A sliver piece (a breakpoint a rounding error after a tick start) followed by a full
    /// piece: the warm predictor must not extrapolate the sliver's polynomial, and the
    /// result must match a cold solve.
    #[test]
    fn collocation_survives_sliver_pieces() {
        let f = |_t: f64, y: &[f64; 2]| [440.0 / 96_000.0 * (1.0 + 18.0 * crate::simd::sin_cycles(y[1])), 880.0 / 96_000.0];
        let mut warm = ColWarm::default();
        let y0 = [0.3, 0.7];
        let p0 = collocate_warm(&f, y0, 0.0, 7.3e-12, &mut warm);
        let y1 = [p0[0].eval(7.3e-12), p0[1].eval(7.3e-12)];
        let p1 = collocate_warm(&f, y1, 7.3e-12, 0.5, &mut warm);
        let cold = collocate(&f, y1, 7.3e-12, 0.5);
        for v in 0..2 {
            let (w, c) = (p1[v].eval(0.5), cold[v].eval(0.5));
            assert!(w.is_finite() && (w - c).abs() < 1e-13, "component {v}: warm {w} cold {c}");
        }
    }

    /// Defect control: a gentle network keeps one piece per span; the case-4 cross-FM pair at
    /// full depth splits its spans and lands closer to a finely integrated reference than
    /// the unsplit solve; the output keeps one polynomial per span either way.
    #[test]
    fn defect_control_splits_only_stiff_networks() {
        let field = |d: f64| move |_t: f64, y: &[f64; 2]| {
            [(523.25 + d * crate::simd::sin_cycles(y[1])) / 96_000.0, (783.99 + 0.85 * d * crate::simd::sin_cycles(y[0])) / 96_000.0]
        };
        let halves = [(0.0, 0.5), (0.5, 1.0)];
        let fine: Vec<(f64, f64)> = (0..32).map(|i| (i as f64 / 32.0, (i + 1) as f64 / 32.0)).collect();
        let run = |d: f64, adaptive: bool, spans: &[(f64, f64)], ticks: usize| {
            let f = field(d);
            let mut o = OdeOsc::<2>::new([0.1, 0.6], [true, true]);
            o.adaptive = adaptive;
            let mut max_level = 0;
            for j in 0..ticks {
                let out = o.tick(j as f64, spans, &f);
                assert_eq!(out.len(), spans.len());
                max_level = max_level.max(o.level);
            }
            (o.y, max_level)
        };
        let (_, gentle) = run(200.0, true, &halves, 200);
        assert_eq!(gentle, 0, "a gentle network must not split");
        let (ya, level) = run(16_000.0, true, &halves, 300);
        let (yc, _) = run(16_000.0, false, &halves, 300);
        let (yr, _) = run(16_000.0, false, &fine, 300);
        let wrap = |x: f64| (x - x.round()).abs();
        let err = |y: [f64; 2]| wrap(y[0] - yr[0]).max(wrap(y[1] - yr[1]));
        assert!(level >= 1, "the stiff pair must split");
        eprintln!("level {level}: split {:.2e}, unsplit {:.2e}", err(ya), err(yc));
        assert!(err(ya) * 10.0 < err(yc), "split {:.2e} vs unsplit {:.2e}", err(ya), err(yc));
    }

    #[test]
    fn lu_solves_pivoted_systems() {
        // a system whose elimination pivots in several later columns
        let n = 6;
        let a: Vec<f64> = (0..n * n).map(|i| (((i * 7919) % 31) as f64 - 15.0) * if i % 5 == 0 { 1e-3 } else { 1.0 }).collect();
        let x: Vec<f64> = (0..n).map(|i| i as f64 - 2.5).collect();
        let mut b: Vec<f64> = (0..n).map(|r| (0..n).map(|c| a[r * n + c] * x[c]).sum()).collect();
        let mut m = a.clone();
        let mut piv = vec![0; n];
        lu_factor(&mut m, n, &mut piv);
        lu_solve(&m, &piv, &mut b, n);
        for i in 0..n {
            assert!((b[i] - x[i]).abs() < 1e-10, "{i}: {} vs {}", b[i], x[i]);
        }
    }

    #[test]
    fn v3_filter_meets_design() {
        let f = V3Filter::new();
        assert!((f.gain(0.0) - 1.0).abs() < 1e-12);
        let mag = |c: (f64, f64)| (c.0 * c.0 + c.1 * c.1).sqrt();
        let mut worst_ring = 0.0_f64;
        for i in 0..=4000 {
            let th = 0.79 + 3.21 * i as f64 / 4000.0;
            worst_ring = worst_ring.max(mag(f.ring_response(th)));
        }
        let mut worst_hb = 0.0_f64;
        for i in 0..=2000 {
            let th = 0.2917 + (0.5 - 0.2917) * i as f64 / 2000.0;
            worst_hb = worst_hb.max(mag(f.hb_response(th)));
        }
        let db = |x: f64| 20.0 * x.max(1e-300).log10();
        eprintln!("ring stopband {:.1} dB, halfband stopband {:.1} dB, gain at 20 kHz {:.6} dB", db(worst_ring), db(worst_hb), db(f.gain(20_000.0 / 96_000.0)));
        assert!(db(worst_ring) < -190.0 && db(worst_hb) < -190.0);
    }

    /// The SIMD ring dot product equals the scalar one.
    #[test]
    fn simd_ring_dot_matches_scalar() {
        let f = V3Filter::new();
        let mut seed = 7_u64;
        let mom: Vec<Moments> = (0..RING_TICKS).map(|_| std::array::from_fn(|_| rng(&mut seed) - 0.5)).collect();
        for pos in 0..RING_TICKS {
            let mut s = 0.0;
            for m in 0..RING_TICKS {
                for d in 0..MOMENTS {
                    s += f.b[m][d] * mom[(pos + RING_TICKS - m) % RING_TICKS][d];
                }
            }
            let v = crate::simd::ring_dot(&f.b, &mom, pos);
            assert!((s - v).abs() < 1e-15, "{s} vs {v}");
        }
    }
}

#[cfg(test)]
mod simd_tests {
    use super::*;

    #[test]
    fn sin_cycles_matches_libm() {
        let mut worst = 0.0_f64;
        for i in 0..2_000_000 {
            let x = -3.0 + 6.0 * i as f64 / 2_000_000.0 + 1e-9 * (i % 7) as f64;
            // reference on the exactly reduced argument (libm's own `TAU * x` would round
            // an argument of up to 6π, an input error ~10x larger than the one tested)
            let r = x - x.round();
            worst = worst.max((simd::sin_cycles(x) - (TAU * r).sin()).abs());
        }
        assert!(worst < 4e-16, "worst {worst:e}");
    }

    /// The vector recurrence of `poly_moments` equals Gauss–Legendre on the same piece.
    #[test]
    fn poly_moments_matches_gauss() {
        let mut seed = 99_u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..500 {
            let f: Vec<f64> = (0..15).map(|_| 2.0 * rnd() - 1.0).collect();
            let (x, y) = (rnd(), rnd());
            let (a, b) = (x.min(y), x.max(y));
            let (mut m1, mut m2) = ([0.0; MOMENTS], [0.0; MOMENTS]);
            poly_piece(&mut m1, a, b, &f, 0.0, 1.0);
            let (gx, gw) = gauss_legendre(24);
            let (c, h) = (0.5 * (a + b), 0.5 * (b - a));
            for (xi, wi) in gx.iter().zip(&gw) {
                let u = c + h * xi;
                let fu = f.iter().rev().fold(0.0, |acc, ck| acc * u + ck);
                let p = legendre16(2.0 * u - 1.0);
                for d in 0..MOMENTS {
                    m2[d] += h * wi * fu * p[d];
                }
            }
            for d in 0..MOMENTS {
                assert!((m1[d] - m2[d]).abs() < 1e-12, "d {d}: {} vs {}", m1[d], m2[d]);
            }
        }
    }
}
