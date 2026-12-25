//! The established anti-aliasing methods, at the same 2x rate as CB-SPMP v3, for the cases
//! with an analytic frequency law and a piecewise-polynomial waveform:
//!
//! * **polyBLEP / polyBLAMP**: 2-sample polynomial residuals (Välimäki et al.), the method
//!   most software synthesizers use;
//! * **sinc-BLEP / sinc-BLAMP**: residuals of a Kaiser-windowed sinc (β = 10, cut-off
//!   0.45 of the 2x rate, ±16 samples), the high-quality tabulated BLEP.
//!
//! Both get the same help as v3: the phase is integrated by Simpson's rule per sample (so the
//! comparison measures the anti-aliasing, not a phase accumulator), every discontinuity of
//! value (BLEP) and of slope (BLAMP) is corrected at its exact crossing time on the
//! sample's linear phase, as the methods prescribe, and the 2x signal is decimated by v3's
//! own −202 dB halfband.

use std::f64::consts::PI;

/// A band-limited step: tabulated residuals of the step (`r1`) and of the ramp (`r2`) of
/// a kernel supported on `[−z, z]` samples.
pub struct Blep {
    pub z: usize,
    res: usize,
    r1: Vec<f64>,
    r2: Vec<f64>,
}

impl Blep {
    fn from_kernel(z: usize, kernel: &dyn Fn(f64) -> f64) -> Self {
        let res = 8192;
        let n = 2 * z * res + 1;
        let dx = 1.0 / res as f64;
        let x_at = |i: usize| -(z as f64) + i as f64 * dx;
        let k: Vec<f64> = (0..n).map(|i| kernel(x_at(i))).collect();
        // ∫k by the trapezoid rule, normalised to a unit step
        let mut c = vec![0.0; n];
        for i in 1..n {
            c[i] = c[i - 1] + 0.5 * dx * (k[i - 1] + k[i]);
        }
        let tot = c[n - 1];
        // `r1` holds the continuous band-limited step H; the unit step is subtracted at
        // lookup, so interpolation never straddles the residual's jump at 0
        let r1: Vec<f64> = (0..n).map(|i| c[i] / tot).collect();
        // r2 = ∫(H − step): continuous, accumulated exactly across 0
        let mut r2 = vec![0.0; n];
        for i in 1..n {
            let (xa, xb) = (x_at(i - 1), x_at(i));
            let step_int = xb.max(0.0) - xa.max(0.0);
            r2[i] = r2[i - 1] + 0.5 * dx * (r1[i - 1] + r1[i]) - step_int;
        }
        Self { z, res, r1, r2 }
    }

    /// The 2-sample polynomial BLEP (triangular kernel).
    pub fn poly() -> Self {
        Self::from_kernel(1, &|x: f64| (1.0 - x.abs()).max(0.0))
    }

    /// Kaiser-windowed sinc, β = 10, cut-off 0.45 of the sample rate, ±16 samples.
    pub fn sinc() -> Self {
        let (z, fc, beta) = (16usize, 0.45, 10.0);
        let i0b = bessel_i0(beta);
        Self::from_kernel(z, &move |x: f64| {
            let r = x / z as f64;
            if r.abs() >= 1.0 {
                return 0.0;
            }
            let w = bessel_i0(beta * (1.0 - r * r).sqrt()) / i0b;
            let a = 2.0 * fc * x;
            let s = if a.abs() < 1e-12 { 1.0 } else { (PI * a).sin() / (PI * a) };
            2.0 * fc * s * w
        })
    }

    fn lookup(&self, t: &[f64], x: f64) -> f64 {
        let p = (x + self.z as f64) * self.res as f64;
        if p <= 0.0 || p >= (t.len() - 1) as f64 {
            return 0.0;
        }
        let i = p as usize;
        let f = p - i as f64;
        t[i] + f * (t[i + 1] - t[i])
    }

    /// Adds a value jump `j` and a slope jump `ds` (per sample) for an event in the
    /// interval of sample `n`, at time `n − 1 + frac` (`frac ∈ [0, 1]`). Sample `n` and
    /// later hold the post-event waveform, so the step is subtracted from exactly those:
    /// deciding by index, not by the rounded event time, keeps the residual consistent
    /// with the naive samples even when the event lies within rounding of a sample.
    pub fn add(&self, out: &mut [f64], n: usize, frac: f64, j: f64, ds: f64) {
        let z = self.z as f64;
        let base = n as f64 - 1.0;
        let lo = (base + frac - z).ceil().max(0.0) as usize;
        let hi = ((base + frac + z).floor() as usize).min(out.len().saturating_sub(1));
        for (m, o) in out.iter_mut().enumerate().take(hi + 1).skip(lo) {
            let x = (m as f64 - base) - frac;
            let h = if x <= -z { 0.0 } else if x >= z { 1.0 } else { self.lookup(&self.r1, x) };
            let after = m >= n;
            let r1 = h - if after { 1.0 } else { 0.0 };
            let r2 = self.lookup(&self.r2, x) - if after && x < 0.0 { x } else if !after && x > 0.0 { -x } else { 0.0 };
            *o += j * r1 + ds * r2;
        }
    }
}

fn bessel_i0(x: f64) -> f64 {
    let (mut s, mut t, mut k) = (1.0, 1.0, 1.0);
    while t > 1e-17 * s {
        t *= (x / (2.0 * k)).powi(2);
        s += t;
        k += 1.0;
    }
    s
}

/// A piecewise-polynomial waveform of the phase with breakpoints: value and slope (per
/// cycle) left and right of each breakpoint follow from `w`/`dw` evaluated just beside it.
pub struct Wave<'a> {
    pub w: &'a dyn Fn(f64) -> f64,
    pub dw: &'a dyn Fn(f64) -> f64,
    /// Breakpoint offsets within the cycle, in `[0, 1)`.
    pub levels: &'a [f64],
}

/// Adds the corrections for every breakpoint the phase crosses during the part
/// `[t0, t0 + dt]` of sample `n`'s interval, with output gain `amp`. The phase over the
/// part is the quadratic through `p0`, `pm` (its midpoint) and `p1`: every crossing,
/// including the pair around a thru-zero turning point, is solved on it, and its local
/// slope sets the direction of the jump and the slope change. (Textbook BLEP uses the
/// straight line from `p0` to `p1`; the quadratic is a stronger competitor.)
#[allow(clippy::too_many_arguments)]
pub fn correct_segment(blep: &Blep, out: &mut [f64], n: usize, t0: f64, dt: f64, p0: f64, pm: f64, p1: f64, wave: &Wave, amp: f64) {
    // φ(s) = p0 + b s + c s², s ∈ [0, 1]
    let b = 4.0 * pm - 3.0 * p0 - p1;
    let c = 2.0 * p1 + 2.0 * p0 - 4.0 * pm;
    let phi = |s: f64| p0 + s * (b + s * c);
    let mut lo = p0.min(p1);
    let mut hi = p0.max(p1);
    let s_ext = if c != 0.0 { -b / (2.0 * c) } else { -1.0 };
    if s_ext > 0.0 && s_ext < 1.0 {
        lo = lo.min(phi(s_ext));
        hi = hi.max(phi(s_ext));
    }
    if hi == lo {
        return;
    }
    const E: f64 = 1e-9;
    let mut roots: Vec<f64> = Vec::with_capacity(2);
    for &off in wave.levels {
        let mut k = (lo - off).floor();
        while k + off <= hi {
            let l = k + off;
            k += 1.0;
            // s ∈ (0, 1] with φ(s) = l
            roots.clear();
            let q = p0 - l;
            if c.abs() < 1e-14 * (b.abs() + 1e-300) {
                if b != 0.0 {
                    roots.push(-q / b);
                }
            } else {
                let disc = b * b - 4.0 * c * q;
                if disc >= 0.0 {
                    let sq = disc.sqrt();
                    let t = -0.5 * (b + b.signum() * sq);
                    if t != 0.0 {
                        roots.push(t / c);
                        roots.push(q / t);
                    }
                }
            }
            roots.retain(|&s| s > 0.0 && s < 1.0);
            roots.sort_by(f64::total_cmp);
            // agree with the naive samples, which see the phase above the level iff φ ≥ l:
            // the number of crossings must have the parity of the side change. A mismatch
            // is a root within rounding of an end: add it at s = 1, or drop the root
            // nearest an end
            let changed = (p0 >= l) != (p1 >= l);
            if changed != (roots.len() % 2 == 1) {
                if roots.is_empty() {
                    roots.push(1.0);
                } else {
                    let (i, _) = roots
                        .iter()
                        .enumerate()
                        .map(|(i, &s)| (i, s.min(1.0 - s)))
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .unwrap();
                    roots.remove(i);
                }
            }
            for &s in roots.iter() {
                let rate = b + 2.0 * c * s; // cycles per unit s
                if rate == 0.0 {
                    continue;
                }
                let dir = rate.signum();
                let j = (wave.w)(l + dir * E) - (wave.w)(l - dir * E);
                let ds = ((wave.dw)(l + dir * E) - (wave.dw)(l - dir * E)) * rate / dt;
                blep.add(out, n, (t0 + s * dt).clamp(0.0, 1.0), amp * j, amp * ds);
            }
        }
    }
}
