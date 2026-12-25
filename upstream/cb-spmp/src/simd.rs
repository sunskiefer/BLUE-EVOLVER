//! SIMD kernels of the v3 engine.
//!
//! The data layout is chosen for the vector units: one tick's 16 Legendre moments are 4
//! AVX2 (`f64x4`) or 8 NEON (`f64x2`) registers, and the 32×16 ring kernel is one
//! contiguous row-major block, so the ring convolution is 512 fused multiply-adds into
//! four independent accumulators with no shuffles. Paths: AVX2 + FMA on x86-64 (selected
//! at run time), NEON on aarch64, and a scalar fallback with the same summation order per
//! lane. Every path is tested against the scalar definition.

use crate::exact::{Moments, MOMENTS, RING_TICKS};
use std::sync::atomic::{AtomicBool, Ordering};

static FORCE_SCALAR: AtomicBool = AtomicBool::new(false);

/// Forces the scalar paths (for benchmarking the vector kernels against them).
pub fn set_force_scalar(on: bool) {
    FORCE_SCALAR.store(on, Ordering::Relaxed);
}

/// Whether [`set_force_scalar`] is on.
#[inline]
pub(crate) fn scalar_forced() -> bool {
    FORCE_SCALAR.load(Ordering::Relaxed)
}

/// Whether the AVX2 + FMA kernels run (detected once by std, cached).
#[inline(always)]
#[allow(dead_code)]
fn use_avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        !FORCE_SCALAR.load(Ordering::Relaxed) && std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// Whether the AVX2 + FMA kernels are selected (for kernels outside this module).
#[inline(always)]
pub fn avx2_active() -> bool {
    use_avx2()
}

/// Which kernel set is active: `"avx2+fma"`, `"neon"` or `"scalar"`.
pub fn active_isa() -> &'static str {
    if cfg!(target_arch = "aarch64") && !FORCE_SCALAR.load(Ordering::Relaxed) {
        "neon"
    } else if use_avx2() {
        "avx2+fma"
    } else {
        "scalar"
    }
}

/// `Σ_m Σ_d b[m][d] · mom[(pos − m) mod RING_TICKS][d]`.
#[inline]
pub fn ring_dot(b: &[Moments], mom: &[Moments], pos: usize) -> f64 {
    // the vector kernels read 16 values from each of RING_TICKS rows unchecked: the lengths
    // are checked here in every build, and every row index comes from `v3_ring_tap`
    // (proved < 32 for all inputs in anneal/v3_ring_tap)
    assert!(b.len() == RING_TICKS && mom.len() == RING_TICKS, "ring_dot: {} / {} rows", b.len(), mom.len());
    #[cfg(target_arch = "x86_64")]
    {
        if use_avx2() {
            // SAFETY: the features were detected at run time; lengths asserted above.
            return unsafe { ring_dot_avx2(b, mom, pos) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if !FORCE_SCALAR.load(Ordering::Relaxed) {
            // SAFETY: NEON is part of the aarch64 baseline; lengths asserted above.
            return unsafe { ring_dot_neon(b, mom, pos) };
        }
    }
    #[allow(unreachable_code)]
    ring_dot_scalar(b, mom, pos)
}

pub fn ring_dot_scalar(b: &[Moments], mom: &[Moments], pos: usize) -> f64 {
    let mut acc = [0.0_f64; 4];
    for m in 0..RING_TICKS {
        let x = &mom[crate::verify_targets::v3_ring_tap(pos, m).1];
        for d in 0..MOMENTS {
            acc[d % 4] += b[m][d] * x[d];
        }
    }
    (acc[0] + acc[1]) + (acc[2] + acc[3])
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn ring_dot_avx2(b: &[Moments], mom: &[Moments], pos: usize) -> f64 {
    use std::arch::x86_64::*;
    // SAFETY: caller guarantees AVX2 + FMA and RING_TICKS rows of MOMENTS (= 16) values.
    unsafe {
    let mut a0 = _mm256_setzero_pd();
    let mut a1 = _mm256_setzero_pd();
    let mut a2 = _mm256_setzero_pd();
    let mut a3 = _mm256_setzero_pd();
    for m in 0..RING_TICKS {
        // both indices < 32 for every input (anneal/v3_ring_tap)
        let (row, slot) = crate::verify_targets::v3_ring_tap(pos, m);
        let bp = b.get_unchecked(row).as_ptr();
        let xp = mom.get_unchecked(slot).as_ptr();
        a0 = _mm256_fmadd_pd(_mm256_loadu_pd(bp), _mm256_loadu_pd(xp), a0);
        a1 = _mm256_fmadd_pd(_mm256_loadu_pd(bp.add(4)), _mm256_loadu_pd(xp.add(4)), a1);
        a2 = _mm256_fmadd_pd(_mm256_loadu_pd(bp.add(8)), _mm256_loadu_pd(xp.add(8)), a2);
        a3 = _mm256_fmadd_pd(_mm256_loadu_pd(bp.add(12)), _mm256_loadu_pd(xp.add(12)), a3);
    }
    let s = _mm256_add_pd(_mm256_add_pd(a0, a1), _mm256_add_pd(a2, a3));
    let lo = _mm256_castpd256_pd128(s);
    let hi = _mm256_extractf128_pd::<1>(s);
    let v = _mm_add_pd(lo, hi);
    _mm_cvtsd_f64(_mm_add_sd(v, _mm_unpackhi_pd(v, v)))
    }
}

#[cfg(target_arch = "aarch64")]
unsafe fn ring_dot_neon(b: &[Moments], mom: &[Moments], pos: usize) -> f64 {
    use std::arch::aarch64::*;
    // SAFETY: NEON is baseline on aarch64; RING_TICKS rows of 16 values.
    unsafe {
    let mut acc = [vdupq_n_f64(0.0); 8];
    for m in 0..RING_TICKS {
        // both indices < 32 for every input (anneal/v3_ring_tap)
        let (row, slot) = crate::verify_targets::v3_ring_tap(pos, m);
        let bp = b.get_unchecked(row).as_ptr();
        let xp = mom.get_unchecked(slot).as_ptr();
        for (i, a) in acc.iter_mut().enumerate() {
            *a = vfmaq_f64(*a, vld1q_f64(bp.add(2 * i)), vld1q_f64(xp.add(2 * i)));
        }
    }
    let mut s = vdupq_n_f64(0.0);
    for a in acc {
        s = vaddq_f64(s, a);
    }
    vaddvq_f64(s)
    }
}

/// Symmetric half-band dot product: `h[c]·y(c) + Σ_{k odd} h[c−k]·(y(c−k) + y(c+k))`, where
/// `y(i)` is the sample `i` ticks back and `taps_odd[j] = h[c − (2j + 1)]`.
/// `hist` holds the newest sample at `hist[newest]`, ring length a power of two.
#[inline]
pub fn halfband_dot(h_c: f64, taps_odd: &[f64], hist: &[f64], newest: usize, c: usize) -> f64 {
    let mask = hist.len() - 1;
    let at = |i: usize| hist[(newest + hist.len() - i) & mask];
    let mut acc = [0.0_f64; 4];
    for (j, h) in taps_odd.iter().enumerate() {
        let k = 2 * j + 1;
        acc[j % 4] += h * (at(c - k) + at(c + k));
    }
    h_c * at(c) + ((acc[0] + acc[1]) + (acc[2] + acc[3]))
}

// ------------------------------------------------------------------ multiversioned kernels
//
// The bodies below are plain fixed-size lane code; each is compiled twice, once for the
// baseline target and once inside an `avx2,fma` function (selected at run time), so LLVM
// emits 256-bit FMA code for the latter. On aarch64 the baseline already has NEON.

/// `Σ_n wf[n] · P_d(xs[n])` added into `mu[d]` for `d < 16`; nodes run four to a vector
/// (lanes = nodes), the Legendre recurrence in registers.
#[inline]
pub fn legendre_accumulate(mu: &mut Moments, xs: &[f64], wf: &[f64]) {
    #[cfg(target_arch = "x86_64")]
    {
        if use_avx2() {
            // SAFETY: features detected at run time.
            return unsafe { legendre_accumulate_avx2(mu, xs, wf) };
        }
    }
    legendre_accumulate_body::<false>(mu, xs, wf)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn legendre_accumulate_avx2(mu: &mut Moments, xs: &[f64], wf: &[f64]) {
    legendre_accumulate_body::<true>(mu, xs, wf)
}

/// `a·b + c`: fused in the AVX2 versions (`F = true`), plain in the scalar fallbacks, so a
/// baseline build never calls the software `fma` emulation.
#[inline(always)]
fn fm<const F: bool>(a: f64, b: f64, c: f64) -> f64 {
    if F { a.mul_add(b, c) } else { a * b + c }
}

/// Recurrence coefficients `P_{n+1} = A_n x P_n − B_n P_{n−1}`.
const REC_A: [f64; MOMENTS] = {
    let mut a = [0.0; MOMENTS];
    let mut n = 0;
    while n < MOMENTS {
        a[n] = (2 * n + 1) as f64 / (n + 1) as f64;
        n += 1;
    }
    a
};
const REC_B: [f64; MOMENTS] = {
    let mut b = [0.0; MOMENTS];
    let mut n = 0;
    while n < MOMENTS {
        b[n] = n as f64 / (n + 1) as f64;
        n += 1;
    }
    b
};

#[inline(always)]
fn legendre_accumulate_body<const F: bool>(mu: &mut Moments, xs: &[f64], wf: &[f64]) {
    let mut acc = [[0.0_f64; 4]; MOMENTS];
    let n = xs.len();
    let mut i = 0;
    while i < n {
        let mut x = [0.0; 4];
        let mut w = [0.0; 4];
        for l in 0..4 {
            if i + l < n {
                x[l] = xs[i + l];
                w[l] = wf[i + l];
            }
        }
        let mut pm = [1.0_f64; 4];
        let mut pc = x;
        for l in 0..4 {
            acc[0][l] += w[l];
            acc[1][l] = fm::<F>(w[l], pc[l], acc[1][l]);
        }
        for d in 1..MOMENTS - 1 {
            let mut pn = [0.0; 4];
            for l in 0..4 {
                pn[l] = fm::<F>(REC_A[d] * x[l], pc[l], -REC_B[d] * pm[l]);
                acc[d + 1][l] = fm::<F>(w[l], pn[l], acc[d + 1][l]);
            }
            pm = pc;
            pc = pn;
        }
        i += 4;
    }
    for d in 0..MOMENTS {
        mu[d] += (acc[d][0] + acc[d][1]) + (acc[d][2] + acc[d][3]);
    }
}

/// `mu += Σ_i q[i] · cols[i]` over `i < len` (16-wide axpys: four AVX2 FMAs each).
#[inline]
pub fn axpy_columns(mu: &mut Moments, cols: &[Moments; MOMENTS], q: &Moments, len: usize) {
    #[cfg(target_arch = "x86_64")]
    {
        if use_avx2() {
            // SAFETY: features detected at run time.
            return unsafe { axpy_columns_avx2(mu, cols, q, len) };
        }
    }
    axpy_columns_body::<false>(mu, cols, q, len)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn axpy_columns_avx2(mu: &mut Moments, cols: &[Moments; MOMENTS], q: &Moments, len: usize) {
    axpy_columns_body::<true>(mu, cols, q, len)
}

#[inline(always)]
fn axpy_columns_body<const F: bool>(mu: &mut Moments, cols: &[Moments; MOMENTS], q: &Moments, len: usize) {
    let mut acc = *mu;
    for i in 0..len.min(MOMENTS) {
        let qi = q[i];
        for d in 0..MOMENTS {
            acc[d] = fm::<F>(qi, cols[i][d], acc[d]);
        }
    }
    *mu = acc;
}

/// `self·a + b`, fused where the build target has hardware FMA, else unfused. Scalar code
/// uses this: on a baseline x86-64 build `f64::mul_add` is a slow software emulation,
/// while the vector kernels above get hardware FMA from their `avx2,fma` versions.
pub trait MulAddFast {
    fn madd(self, a: f64, b: f64) -> f64;
}

impl MulAddFast for f64 {
    #[inline(always)]
    fn madd(self, a: f64, b: f64) -> f64 {
        if cfg!(target_feature = "fma") { self.mul_add(a, b) } else { self * a + b }
    }
}

// ------------------------------------------------------------------ sine, piece moments

/// `sin 2πx`, branch-free and vectorisable: exact reduction in cycles (`x − round(x)`,
/// then the quadrant symmetry `x → ±½ − x`, both exact in floating point), then the odd
/// Taylor polynomial of `sin t`, `t = 2πx ∈ [−π/2, π/2]`, to degree 25 (truncation below
/// 2e-23). Same input rounding as `(TAU * x).sin()`; agrees with libm to ~1 ulp (tested).
#[inline(always)]
pub fn sin_cycles(x: f64) -> f64 {
    sin_cycles_impl::<{ cfg!(target_feature = "fma") }>(x)
}

#[inline(always)]
fn sin_cycles_impl<const F: bool>(x: f64) -> f64 {
    const MAGIC: f64 = 6_755_399_441_055_744.0; // 1.5·2^52: round to nearest
    let r = (x + MAGIC) - MAGIC;
    let mut y = x - r; // [−½, ½]
    y = if y > 0.25 { 0.5 - y } else { y };
    y = if y < -0.25 { -0.5 - y } else { y };
    let t = std::f64::consts::TAU * y;
    let t2 = t * t;
    // 1/(2k+1)! with alternating signs, k = 12 … 1
    const C: [f64; 12] = [
        1.0 / 15_511_210_043_330_985_984_000_000.0, // 1/25!
        -1.0 / 25_852_016_738_884_976_640_000.0,    // 1/23!
        1.0 / 51_090_942_171_709_440_000.0,         // 1/21!
        -1.0 / 121_645_100_408_832_000.0,           // 1/19!
        1.0 / 355_687_428_096_000.0,                // 1/17!
        -1.0 / 1_307_674_368_000.0,                 // 1/15!
        1.0 / 6_227_020_800.0,                      // 1/13!
        -1.0 / 39_916_800.0,                        // 1/11!
        1.0 / 362_880.0,                            // 1/9!
        -1.0 / 5_040.0,                             // 1/7!
        1.0 / 120.0,                                // 1/5!
        -1.0 / 6.0,                                 // 1/3!
    ];
    let mut p = C[0];
    for c in &C[1..] {
        p = fm::<F>(p, t2, *c);
    }
    fm::<F>(p * t2, t, t)
}

/// Moments `μ_d += ∫_{−h}^{h} P_d(x0 + 2v) f(v) dv`, `f(v) = Σ_{j<len} fv[j] v^j`, exactly:
/// `q⁽⁰⁾_k = ∫ v^k f` (even powers only), then the Legendre recurrence lifted to the
/// moment vectors, `q⁽ⁿ⁺¹⁾_k = A_n (x0 q⁽ⁿ⁾_k + 2 q⁽ⁿ⁾_{k+1}) − B_n q⁽ⁿ⁻¹⁾_k`,
/// `μ_n = q⁽ⁿ⁾_0` — sixteen-wide vector updates, no matrix.
#[inline]
pub fn poly_moments(mu: &mut Moments, x0: f64, h: f64, fv: &[f64; MOMENTS], len: usize) {
    #[cfg(target_arch = "x86_64")]
    {
        if use_avx2() {
            // SAFETY: features detected at run time.
            return unsafe { poly_moments_avx2(mu, x0, h, fv, len) };
        }
    }
    poly_moments_body::<false>(mu, x0, h, fv, len)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn poly_moments_avx2(mu: &mut Moments, x0: f64, h: f64, fv: &[f64; MOMENTS], len: usize) {
    poly_moments_body::<true>(mu, x0, h, fv, len)
}

#[inline(always)]
fn poly_moments_body<const F: bool>(mu: &mut Moments, x0: f64, h: f64, fv: &[f64; MOMENTS], len: usize) {
    const W: usize = MOMENTS + 4;
    // even-power integrals of v^k over [−h, h]
    let mut iv = [0.0; 2 * MOMENTS + 4];
    let h2 = h * h;
    let mut hp = 2.0 * h;
    let mut k = 0;
    while k < 2 * MOMENTS {
        iv[k] = hp / (k + 1) as f64;
        hp *= h2;
        k += 2;
    }
    let mut pm = [0.0; W];
    for j in 0..len.min(MOMENTS) {
        let fj = fv[j];
        for kk in 0..MOMENTS {
            pm[kk] = fm::<F>(fj, iv[kk + j], pm[kk]);
        }
    }
    let mut pc = [0.0; W];
    for kk in 0..MOMENTS {
        pc[kk] = fm::<F>(x0, pm[kk], 2.0 * pm[kk + 1]);
    }
    mu[0] += pm[0];
    mu[1] += pc[0];
    for n in 1..MOMENTS - 1 {
        let (an, bn) = (REC_A[n], REC_B[n]);
        let mut nx = [0.0; W];
        for kk in 0..MOMENTS {
            nx[kk] = fm::<F>(an, fm::<F>(x0, pc[kk], 2.0 * pc[kk + 1]), -bn * pm[kk]);
        }
        mu[n + 1] += nx[0];
        pm = pc;
        pc = nx;
    }
}

/// Moments of `sin 2πφ(u)` over `[a, b]` by 16-point Gauss–Legendre, all in vectors: the
/// phase polynomial at the 16 nodes (Horner), [`sin_cycles`], the Legendre recurrence.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn sine_moments(mu: &mut Moments, c: &[f64; 8], a0: f64, inv_l: f64, a: f64, b: f64, gx: &[f64], gw: &[f64]) {
    #[cfg(target_arch = "x86_64")]
    {
        if use_avx2() {
            // SAFETY: features detected at run time.
            return unsafe { sine_moments_avx2(mu, c, a0, inv_l, a, b, gx, gw) };
        }
    }
    sine_moments_body::<false>(mu, c, a0, inv_l, a, b, gx, gw)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn sine_moments_avx2(mu: &mut Moments, c: &[f64; 8], a0: f64, inv_l: f64, a: f64, b: f64, gx: &[f64], gw: &[f64]) {
    sine_moments_body::<true>(mu, c, a0, inv_l, a, b, gx, gw)
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn sine_moments_body<const F: bool>(mu: &mut Moments, c: &[f64; 8], a0: f64, inv_l: f64, a: f64, b: f64, gx: &[f64], gw: &[f64]) {
    let (m, h) = (0.5 * (a + b), 0.5 * (b - a));
    let mut x = [0.0; 16];
    let mut wf = [0.0; 16];
    for i in 0..16 {
        let u = fm::<F>(h, gx[i], m);
        let s = (u - a0) * inv_l;
        let mut p = c[7];
        for k in (0..7).rev() {
            p = fm::<F>(p, s, c[k]);
        }
        x[i] = 2.0 * u - 1.0;
        wf[i] = h * gw[i] * sin_cycles_impl::<F>(p);
    }
    legendre_accumulate_body::<F>(mu, &x, &wf);
}

/// Lanes of [`matvec_cols`]: the largest collocation system (7 stages × 4 components = 28)
/// padded to a multiple of the AVX2 width.
pub const MV_LANES: usize = 32;

/// `out = Σ_{j<n} x[j] · cols[j]` over all [`MV_LANES`] lanes: a dense matrix–vector
/// product with the matrix stored by columns (eight AVX2 FMAs per column).
#[inline]
pub fn matvec_cols(out: &mut [f64; MV_LANES], cols: &[[f64; MV_LANES]], x: &[f64]) {
    #[cfg(target_arch = "x86_64")]
    {
        if use_avx2() {
            // SAFETY: features detected at run time.
            return unsafe { matvec_cols_avx2(out, cols, x) };
        }
    }
    matvec_cols_body::<false>(out, cols, x)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn matvec_cols_avx2(out: &mut [f64; MV_LANES], cols: &[[f64; MV_LANES]], x: &[f64]) {
    matvec_cols_body::<true>(out, cols, x)
}

#[inline(always)]
fn matvec_cols_body<const F: bool>(out: &mut [f64; MV_LANES], cols: &[[f64; MV_LANES]], x: &[f64]) {
    let mut acc = [0.0; MV_LANES];
    for (c, &xj) in cols.iter().zip(x) {
        for r in 0..MV_LANES {
            acc[r] = fm::<F>(xj, c[r], acc[r]);
        }
    }
    *out = acc;
}
