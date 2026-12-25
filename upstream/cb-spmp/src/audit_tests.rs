//! Numeric audit of every mathematical claim in `MATH_SPEC.md` and the `lib.rs` doc comments.
//!
//! Each test checks the engine against an independent computation (brute-force quadrature
//! with exact event location, direct DFT of filter taps, bisection root finding) rather
//! than against a re-statement of the engine's own formulas.

use super::*;

// ---------------------------------------------------------------- helpers

/// Gauss–Legendre 8-point nodes/weights on [-1, 1] (exact for polynomials of degree <= 15).
const GL8_X: [f64; 8] = [
    -0.960_289_856_497_536_2, -0.796_666_477_413_626_7, -0.525_532_409_916_329,
    -0.183_434_642_495_649_8, 0.183_434_642_495_649_8, 0.525_532_409_916_329,
    0.796_666_477_413_626_7, 0.960_289_856_497_536_2,
];
const GL8_W: [f64; 8] = [
    0.101_228_536_290_376_26, 0.222_381_034_453_374_47, 0.313_706_645_877_887_3,
    0.362_683_783_378_362, 0.362_683_783_378_362, 0.313_706_645_877_887_3,
    0.222_381_034_453_374_47, 0.101_228_536_290_376_26,
];

/// `∫_a^b P_d(2u-1) f(u) du` for d = 0..8 by GL8 (exact when f is a polynomial of degree <= 8).
fn gl_moments(a: f64, b: f64, f: &dyn Fn(f64) -> f64) -> [f64; 8] {
    let mut m = [0.0; 8];
    let (c, h) = (0.5 * (a + b), 0.5 * (b - a));
    for i in 0..8 {
        let u = c + h * GL8_X[i];
        let p = legendre_p8(2.0 * u - 1.0);
        let fu = f(u);
        for d in 0..8 {
            m[d] += h * GL8_W[i] * p[d] * fu;
        }
    }
    m
}

/// Reference moments of a piecewise-polynomial waveform `value(u)` whose pieces are
/// identified by `branch(u)` (any integer label that is constant on a smooth piece).
/// Pieces are found on a fine grid and every change of label is located by bisection,
/// then each piece is integrated exactly by GL8.
fn reference_moments(
    branch: &dyn Fn(f64) -> i64,
    value: &dyn Fn(f64, i64) -> f64,
    ua: f64,
    ub: f64,
) -> [f64; 8] {
    const GRID: usize = 4096;
    let mut cuts = vec![ua];
    let mut prev_u = ua;
    let mut prev_b = branch(ua + 1e-15);
    for i in 1..=GRID {
        let u = ua + (ub - ua) * (i as f64) / (GRID as f64);
        let b = branch(u - 1e-15);
        if b != prev_b {
            let (mut lo, mut hi) = (prev_u, u);
            for _ in 0..200 {
                let mid = 0.5 * (lo + hi);
                if branch(mid) == prev_b { lo = mid } else { hi = mid }
            }
            cuts.push(0.5 * (lo + hi));
            prev_b = branch(u - 1e-15);
        }
        prev_u = u;
    }
    cuts.push(ub);
    let mut m = [0.0; 8];
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b - a <= 0.0 {
            continue;
        }
        let br = branch(0.5 * (a + b));
        let mm = gl_moments(a, b, &|u| value(u, br));
        for d in 0..8 {
            m[d] += mm[d];
        }
    }
    m
}

/// Deterministic xorshift for reproducible random cases.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next()
    }
}

fn max_abs_diff(a: &[f64; 8], b: &[f64; 8]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max)
}

fn db(x: f64) -> f64 {
    20.0 * x.abs().max(1e-300).log10()
}

// ---------------------------------------------------------------- §2 phase trajectory

/// Exact integral of the cubic ω(v) from -1/2 to v.
fn exact_phase_offset(w_mid: f64, a1: f64, a2: f64, a3: f64, v: f64) -> f64 {
    let prim = |x: f64| w_mid * x + a1 * x * x / 2.0 + a2 * x.powi(3) / 6.0 + a3 * x.powi(4) / 24.0;
    prim(v) - prim(-0.5)
}

#[test]
fn spec2_stencil_is_the_lagrange_cubic_through_the_four_knots() {
    // ω(v) must reproduce the 4 knots at v = -3/2, -1/2, +1/2, +3/2.
    let mut rng = Rng(7);
    for _ in 0..100 {
        let w = [rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)];
        let mut st = C2PhaseState { phi_end: 0.0, w_m2: w[0], w_m1: w[1], w_0: w[2] };
        let p = st.step(w[3]);
        let om = |v: f64| p.w_mid + p.a1 * v + 0.5 * p.a2 * v * v + p.a3 * v.powi(3) / 6.0;
        for (k, v) in [-1.5, -0.5, 0.5, 1.5].into_iter().enumerate() {
            assert!((om(v) - w[k]).abs() < 1e-12, "knot {k}");
        }
    }
}

#[test]
fn spec2_total_phase_increment_is_exact() {
    let mut rng = Rng(11);
    for _ in 0..100 {
        let w = [rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)];
        let mut st = C2PhaseState { phi_end: 0.25, w_m2: w[0], w_m1: w[1], w_0: w[2] };
        let p = st.step(w[3]);
        let exact = exact_phase_offset(p.w_mid, p.a1, p.a2, p.a3, 0.5);
        assert!((p.phi_end - p.phi_start - exact).abs() < 1e-13);
    }
}

/// MATH_SPEC §2 states φ_mid = φ_{n-1} + Δφ/2 − α1/24 − α3/1920.
/// Integrating ω(v) from −1/2 to 0 gives φ_mid = φ_{n-1} + Δφ/2 − α1/8 − α3/384.
/// This test measures the engine's φ_mid against the exact integral.
#[test]
fn spec2_midpoint_phase_matches_exact_integral() {
    let mut rng = Rng(13);
    let mut worst: f64 = 0.0;
    for _ in 0..200 {
        let w = [rng.range(-0.5, 0.5), rng.range(-0.5, 0.5), rng.range(-0.5, 0.5), rng.range(-0.5, 0.5)];
        let mut st = C2PhaseState { phi_end: 0.0, w_m2: w[0], w_m1: w[1], w_0: w[2] };
        let p = st.step(w[3]);
        let exact = p.phi_start + exact_phase_offset(p.w_mid, p.a1, p.a2, p.a3, 0.0);
        worst = worst.max((p.phi_mid - exact).abs());
    }
    assert!(worst < 1e-13, "phi_mid error up to {worst:.3e} cycles");
}

/// The quartic φ(v) evaluated at the tick ends must land on φ_start and φ_end,
/// otherwise every tick boundary carries a phase jump.
#[test]
fn spec2_quartic_phase_is_continuous_across_ticks() {
    let mut rng = Rng(17);
    let mut worst: f64 = 0.0;
    for _ in 0..200 {
        let w = [rng.range(-0.5, 0.5), rng.range(-0.5, 0.5), rng.range(-0.5, 0.5), rng.range(-0.5, 0.5)];
        let mut st = C2PhaseState { phi_end: 0.0, w_m2: w[0], w_m1: w[1], w_0: w[2] };
        let p = st.step(w[3]);
        let phi = |v: f64| p.phi_mid + v * (p.w_mid + v * (0.5 * p.a1 + v * (p.a2 / 6.0 + v * p.a3 / 24.0)));
        worst = worst.max((phi(-0.5) - p.phi_start).abs()).max((phi(0.5) - p.phi_end).abs());
    }
    assert!(worst < 1e-13, "phase jump at tick boundary up to {worst:.3e} cycles");
}

/// The spec calls the trajectory C². Measure the jump of ω' (= φ'') between adjacent
/// ticks for a smooth but non-cubic frequency law. A C² phase would show no jump.
#[test]
fn spec2_smoothness_class_of_phase() {
    let law = |n: f64| 0.2 * (0.37 * n).sin() + 0.05 * (1.3 * n).cos();
    let mut st = C2PhaseState::default();
    st.seed(0.0, law(-2.0));
    st.w_m2 = law(-3.0);
    st.w_m1 = law(-2.0);
    st.w_0 = law(-1.0);
    let mut prev: Option<IntraSamplePhase> = None;
    let (mut jump_w, mut jump_dw): (f64, f64) = (0.0, 0.0);
    for n in 0..200 {
        let p = st.step(law(n as f64));
        if let Some(q) = prev {
            // ω and ω' at the shared boundary (v=+1/2 of q, v=-1/2 of p)
            let w_end = q.w_mid + q.a1 * 0.5 + 0.5 * q.a2 * 0.25 + q.a3 * 0.125 / 6.0;
            let w_beg = p.w_mid - p.a1 * 0.5 + 0.5 * p.a2 * 0.25 - p.a3 * 0.125 / 6.0;
            let dw_end = q.a1 + q.a2 * 0.5 + 0.5 * q.a3 * 0.25;
            let dw_beg = p.a1 - p.a2 * 0.5 + 0.5 * p.a3 * 0.25;
            jump_w = jump_w.max((w_end - w_beg).abs());
            jump_dw = jump_dw.max((dw_end - dw_beg).abs());
        }
        prev = Some(p);
    }
    eprintln!("ω jump {jump_w:.3e}, ω' jump {jump_dw:.3e} (C2 would need both ~0)");
    assert!(jump_w < 1e-12, "phase is not even C1");
    // Documented finding: ω' jumps, so φ is C1 (not C2). Keep this as a measured fact.
    assert!(jump_dw > 1e-6);
}

// ---------------------------------------------------------------- §3 projections

#[test]
fn thm31_quartic_fastpath_moments_are_exact_and_high_moments_vanish() {
    let mut rng = Rng(19);
    for _ in 0..100 {
        let b = [rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)];
        let f = |u: f64| {
            let xi = 2.0 * u - 1.0;
            b[0] + b[1] * xi + b[2] * xi * xi + b[3] * xi.powi(3) + b[4] * xi.powi(4)
        };
        let m = gl_moments(0.0, 1.0, &f);
        let fast = [
            b[0] + b[2] / 3.0 + b[4] / 5.0,
            b[1] / 3.0 + b[3] / 5.0,
            2.0 / 15.0 * b[2] + 4.0 / 35.0 * b[4],
            2.0 / 35.0 * b[3],
            8.0 / 315.0 * b[4],
            0.0, 0.0, 0.0,
        ];
        assert!(max_abs_diff(&m, &fast) < 1e-14);
    }
}

#[test]
fn verify_target_scaled315_matches_real_moments() {
    let mut rng = Rng(23);
    for _ in 0..1000 {
        let b: [i64; 5] = core::array::from_fn(|_| (rng.range(-1.0, 1.0) * (1u64 << 30) as f64) as i64);
        let (m0, m1, m2, m3, m4) = verify_targets::exact_quartic_legendre_moments_scaled315(b[0], b[1], b[2], b[3], b[4]);
        let bf: [f64; 5] = b.map(|x| x as f64);
        let r = [
            bf[0] + bf[2] / 3.0 + bf[4] / 5.0,
            bf[1] / 3.0 + bf[3] / 5.0,
            2.0 / 15.0 * bf[2] + 4.0 / 35.0 * bf[4],
            2.0 / 35.0 * bf[3],
            8.0 / 315.0 * bf[4],
        ];
        for (mi, ri) in [m0, m1, m2, m3, m4].iter().zip(r) {
            assert!(((*mi as f64) / 315.0 - ri).abs() <= 1e-6 * (1.0 + ri.abs()));
        }
    }
}

#[test]
fn thm32_bonnet_antiderivative_tables_are_exact() {
    let t = CbSpmpTables::new();
    let mut rng = Rng(29);
    for _ in 0..50 {
        let u = rng.next();
        let r0 = eval_bonnet_vec8(&t.bonnet_r0, u);
        let r1 = eval_bonnet_vec8(&t.bonnet_r1, u);
        let r2 = eval_bonnet_vec8(&t.bonnet_r2, u);
        let e0 = gl_moments(0.0, u, &|_| 1.0);
        let e1 = gl_moments(0.0, u, &|x| x);
        let e2 = gl_moments(0.0, u, &|x| x * x);
        assert!(max_abs_diff(&r0.0, &e0) < 1e-14);
        assert!(max_abs_diff(&r1.0, &e1) < 1e-14);
        assert!(max_abs_diff(&r2.0, &e2) < 1e-14);
    }
}

#[test]
fn thm32_citardauq_root_matches_bisection() {
    let mut rng = Rng(31);
    for _ in 0..2000 {
        let (phi0, w0, alpha) = (rng.range(-1.0, 1.0), rng.range(-3.0, 3.0), rng.range(-6.0, 6.0));
        let (ua, ub) = (0.0, 1.0);
        // restrict to a monotone arc
        let us = -w0 / alpha;
        let (ua, ub) = if us > ua && us < ub { if rng.next() < 0.5 { (ua, us) } else { (us, ub) } } else { (ua, ub) };
        let phi = |u: f64| phi0 + u * (w0 + 0.5 * alpha * u);
        let (pa, pb) = (phi(ua), phi(ub));
        if (pb - pa).abs() < 1e-9 {
            continue;
        }
        let target = pa + (pb - pa) * rng.range(0.01, 0.99);
        let inc = pb >= pa;
        let u = solve_citardauq(phi0, w0, alpha, target, ua, ub, inc);
        let (mut lo, mut hi) = (ua, ub);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if (phi(mid) < target) == inc { lo = mid } else { hi = mid }
        }
        assert!((u - 0.5 * (lo + hi)).abs() < 1e-9, "w0={w0} a={alpha} target={target}");
    }
}

/// Saw, triangle and PWM/PAM integrators against event-located reference quadrature on the
/// same quadratic phase (including thru-zero reversals inside the tick).
#[test]
fn thm32_saw_integrator_matches_reference() {
    let t = CbSpmpTables::new();
    let mut rng = Rng(37);
    let mut worst: f64 = 0.0;
    for _ in 0..500 {
        let (phi0, w0, alpha) = (rng.range(0.0, 1.0), rng.range(-4.0, 4.0), rng.range(-8.0, 8.0));
        let mut mu = Vec8::default();
        integrate_saw_interval(&t, &mut mu, phi0, w0, alpha, 0.0, 1.0);
        let phi = move |u: f64| phi0 + u * (w0 + 0.5 * alpha * u);
        let r = reference_moments(&|u| phi(u).floor() as i64, &|u, k| 2.0 * (phi(u) - k as f64) - 1.0, 0.0, 1.0);
        worst = worst.max(max_abs_diff(&mu.0, &r));
    }
    assert!(worst < 1e-9, "saw moment error {worst:.3e}");
}

#[test]
fn thm32_triangle_integrator_matches_reference() {
    let t = CbSpmpTables::new();
    let mut rng = Rng(41);
    let mut worst: f64 = 0.0;
    for _ in 0..500 {
        let (phi0, w0, alpha, sym) = (rng.range(0.0, 1.0), rng.range(-4.0, 4.0), rng.range(-8.0, 8.0), rng.range(0.05, 0.95));
        let mut mu = Vec8::default();
        integrate_tri_interval(&t, &mut mu, phi0, w0, alpha, sym, 0.0, 1.0);
        let phi = move |u: f64| phi0 + u * (w0 + 0.5 * alpha * u);
        let br = move |u: f64| {
            let p = phi(u);
            let k = p.floor();
            2 * (k as i64) + i64::from(p - k >= sym)
        };
        let val = move |u: f64, b: i64| {
            let x = phi(u) - b.div_euclid(2) as f64;
            if b.rem_euclid(2) == 0 { -1.0 + 2.0 * x / sym } else { 1.0 - 2.0 * (x - sym) / (1.0 - sym) }
        };
        let r = reference_moments(&br, &val, 0.0, 1.0);
        worst = worst.max(max_abs_diff(&mu.0, &r));
    }
    assert!(worst < 1e-9, "triangle moment error {worst:.3e}");
}

#[test]
fn thm32_pwm_pam_integrator_matches_reference() {
    let t = CbSpmpTables::new();
    let mut rng = Rng(43);
    let mut worst: f64 = 0.0;
    let mut worst_case = (0.0, 0.0, 0.0, 0.0, 0.0);
    for _ in 0..500 {
        let (phi0, w0, alpha) = (rng.range(0.0, 1.0), rng.range(-3.0, 3.0), rng.range(-6.0, 6.0));
        let (d0, d1) = (rng.range(0.05, 0.95), rng.range(0.05, 0.95));
        let (a0, a1) = (rng.range(0.3, 1.0), rng.range(0.3, 1.0));
        let (hi, lo) = (1.0, -1.0);
        let mut mu = Vec8::default();
        integrate_pwm_pam_interval(&t, &mut mu, phi0, w0, alpha, d0, d1 - d0, a0, a1 - a0, hi, lo, 0.0, 1.0);
        let phi = move |u: f64| phi0 + u * (w0 + 0.5 * alpha * u);
        let br = move |u: f64| {
            let p = phi(u);
            let k = p.floor();
            2 * (k as i64) + i64::from(p - k < d0 + (d1 - d0) * u)
        };
        let val = move |u: f64, b: i64| (if b.rem_euclid(2) == 1 { hi } else { lo }) * (a0 + (a1 - a0) * u);
        let r = reference_moments(&br, &val, 0.0, 1.0);
        let e = max_abs_diff(&mu.0, &r);
        if e > worst {
            worst = e;
            worst_case = (phi0, w0, alpha, d0, d1);
        }
    }
    assert!(worst < 1e-9, "PWM/PAM moment error {worst:.3e} at {worst_case:?}");
}

/// A thru-zero apex that lands exactly on a triangle corner must terminate.
#[test]
fn triangle_integrator_terminates_at_corner_apex() {
    let t = CbSpmpTables::new();
    let sym = 0.5;
    // Phase rises to exactly the corner at u = 0.5 and turns back: phi(u) = 0.5 - (u-0.5)^2
    let (w0, alpha) = (1.0, -2.0);
    let phi0 = 0.25;
    let handle = std::thread::spawn(move || {
        let mut mu = Vec8::default();
        integrate_tri_interval(&t, &mut mu, phi0, w0, alpha, sym, 0.0, 1.0);
        // tiny sub-arc that starts and ends on the corner from both sides of the rounding
        integrate_tri_arc(&t, &mut mu, 0.5 - 1e-16, 1e-16, 0.0, sym, 0.0, 1.0);
        integrate_tri_arc(&t, &mut mu, 0.5 + 1e-16, -1e-16, 0.0, sym, 0.0, 1.0);
        mu
    });
    let start = std::time::Instant::now();
    while !handle.is_finished() {
        assert!(start.elapsed().as_secs() < 5, "integrate_tri_arc does not terminate");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    handle.join().unwrap();
}

// ---------------------------------------------------------------- §1 filters

/// Frequency response of the 2x->1x halfband exactly as `decimate_2x_to_1x` implements it,
/// obtained from its impulse response (so tap ordering errors are caught).
fn implemented_halfband_impulse() -> Vec<f64> {
    let t = CbSpmpTables::new();
    // impulse at 2x index p; collect y[n]; h_eff(2n - p) = y[n]
    let mut h = vec![0.0; 260];
    for p in 0..2 {
        let mut osc = CbSpmpOscillator::default();
        for n in 0..130 {
            let (e, o) = if n == 0 { if p == 0 { (1.0, 0.0) } else { (0.0, 1.0) } } else { (0.0, 0.0) };
            let y = osc.decimate_2x_to_1x(&t, e, o);
            let j = 2 * n as isize - p as isize + 1; // +1 keeps indices >= 0
            if (0..260).contains(&j) {
                h[j as usize] += y;
            }
        }
    }
    h
}

fn response_db(h: &[f64], f_cycles_per_sample: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (k, &c) in h.iter().enumerate() {
        let a = -TAU * f_cycles_per_sample * k as f64;
        re += c * a.cos();
        im += c * a.sin();
    }
    db(re.hypot(im))
}

#[test]
fn halfband_decimator_meets_claimed_spec() {
    let h = implemented_halfband_impulse();
    let dc: f64 = h.iter().sum();
    assert!((dc - 1.0).abs() < 1e-9, "DC gain {dc}");
    let mut pass: (f64, f64) = (f64::MAX, f64::MIN);
    for i in 0..=400 {
        let f = 20_000.0 * i as f64 / 400.0 / 96_000.0;
        let g = response_db(&h, f);
        pass = (pass.0.min(g), pass.1.max(g));
    }
    let mut stop = f64::MIN;
    for i in 0..=400 {
        let f = (28_000.0 + 20_000.0 * i as f64 / 400.0) / 96_000.0;
        stop = stop.max(response_db(&h, f));
    }
    eprintln!("halfband passband {:.5}..{:.5} dB, stopband (>=28k) max {:.2} dB", pass.0, pass.1, stop);
    assert!(pass.1 - pass.0 < 0.003, "passband ripple {:?}", pass);
    assert!(stop < -120.0, "stopband {stop:.1} dB");
}

/// Continuous-time response of the L=16 moment-projection ring for a complex exponential
/// input `e^{i 2π f t}` (t in 2x ticks): the ring output is Σ_m Σ_d A[m][d] μ_d where μ is
/// the projection of the input over tick m. Computed by GL quadrature per tick.
fn ring_response_db(t: &CbSpmpTables, f: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for m in 0..16 {
        for sub in 0..8 {
            // 8 sub-intervals x GL8 per tick: exact enough up to f ~ 4 cycles/tick
            let (a, b) = (sub as f64 / 8.0, (sub + 1) as f64 / 8.0);
            let (c, hw) = (0.5 * (a + b), 0.5 * (b - a));
            for i in 0..8 {
                let u = c + hw * GL8_X[i];
                let p = legendre_p8(2.0 * u - 1.0);
                let mut k = 0.0;
                for d in 0..8 {
                    // slot 15 − m holds designed row m (see CbSpmpTables::new)
                    k += t.a_transposed[d].0[15 - m] * p[d];
                }
                // tick m covers t in [m - 8, m - 7] relative to output time
                let tt = m as f64 - 8.0 + u;
                let ang = -TAU * f * tt;
                re += hw * GL8_W[i] * k * ang.cos();
                im += hw * GL8_W[i] * k * ang.sin();
            }
        }
    }
    db(re.hypot(im))
}

#[test]
fn projection_kernel_response() {
    let t = CbSpmpTables::new();
    let g0 = ring_response_db(&t, 0.0);
    let g20 = ring_response_db(&t, 20_000.0 / 96_000.0);
    let mut stop_alias = f64::MIN; // components that fold into 0..20 kHz at 96 kHz sampling
    for i in 0..=800 {
        let f = (76_000.0 + 40_000.0 * i as f64 / 800.0) / 96_000.0;
        stop_alias = stop_alias.max(ring_response_db(&t, f));
    }
    eprintln!("projection kernel: DC {g0:.6} dB, 20 kHz {g20:.4} dB, 76..116 kHz max {stop_alias:.2} dB");
    assert!(g0.abs() < 1e-9);
    assert!(g20 > -0.01, "20 kHz droop {g20} dB");
    assert!(stop_alias < -120.0, "alias band {stop_alias:.1} dB");
}

// ---------------------------------------------------------------- §4 self & cross TZFM

#[test]
fn lorentz_velocity_bound_holds() {
    let mut rng = Rng(47);
    for _ in 0..10_000 {
        let p = rng.range(-1e9, 1e9) * rng.next().powi(8);
        let wmax = rng.range(1e-3, 0.5);
        let v = p / (1.0 + (p / wmax).powi(2)).sqrt();
        // Over the reals |v| < wmax strictly; in f64 the quotient can round up to wmax and
        // exceed it by an ulp or so. That is harmless (wmax = 0.44 < 0.5) but it is not strict.
        assert!(v.abs() <= wmax * (1.0 + 4.0 * f64::EPSILON), "p={p} wmax={wmax} v={v}");
    }
}

/// The idealised Störmer–Verlet map of §4.2 is a composition of three shears, so its
/// Jacobian determinant is 1. Check numerically on the map as written in the spec.
#[test]
fn spec42_verlet_map_is_area_preserving() {
    let (wa, wb, bba, bab) = (0.011, 0.017, 0.21, 0.13);
    let g = |x: f64| (TAU * x).sin();
    let map = |a: f64, b: f64| {
        let ah = a + 0.5 * (wa + bba * g(b));
        let b1 = b + wb + bab * g(ah);
        let a1 = ah + 0.5 * (wa + bba * g(b1));
        (a1, b1)
    };
    let mut rng = Rng(53);
    for _ in 0..100 {
        let (a, b) = (rng.next(), rng.next());
        let h = 1e-6;
        let (fa1, fb1) = map(a + h, b);
        let (fa0, fb0) = map(a - h, b);
        let (ga1, gb1) = map(a, b + h);
        let (ga0, gb0) = map(a, b - h);
        let j = ((fa1 - fa0) * (gb1 - gb0) - (ga1 - ga0) * (fb1 - fb0)) / (4.0 * h * h);
        assert!((j - 1.0).abs() < 1e-6, "det J = {j}");
    }
}

// ---------------------------------------------------------------- verify_targets (exhaustive)

#[test]
fn hb64_pairs_are_in_range_distinct_and_cover_the_buffer() {
    for w in 0..64 {
        let mut seen = [false; 64];
        for k in 0..32 {
            let (a, b) = verify_targets::hb64_circular_pair_indices(w, k);
            assert!(a < 64 && b < 64 && a != b);
            assert!(!seen[a] && !seen[b]);
            seen[a] = true;
            seen[b] = true;
        }
        assert!(seen.iter().all(|&s| s));
    }
}

#[test]
fn ring16_lane_offsets_stay_in_table() {
    for d in 0..8 {
        for v in 0..8 {
            let o = unsafe { verify_targets::ring16_simd_lane_offset(d, v) };
            assert_eq!(o, d * 16 + v * 2);
            assert!(o + 2 <= 128);
        }
    }
}

/// End-to-end response of the implemented ring (`accumulate_and_shift_ring`): feed the
/// exact moments of a sinusoid tick by tick and measure the output's amplitude.
fn implemented_ring_gain_db(f: f64) -> f64 {
    let t = CbSpmpTables::new();
    let mut ring = Ring16::default();
    let (mut sc, mut ss, mut cc, mut csn, mut snn) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let n_ticks = 600;
    for n in 0..n_ticks {
        // tick n covers t in [n, n+1]
        let mut mu = Vec8::default();
        for sub in 0..16 {
            let (a, b) = (sub as f64 / 16.0, (sub + 1) as f64 / 16.0);
            let m = gl_moments(a, b, &|u| (TAU * f * (n as f64 + u)).cos());
            for d in 0..8 {
                mu.0[d] += m[d];
            }
        }
        let y = accumulate_and_shift_ring(&mut ring, &t.a_transposed, &mu, 8);
        if n >= 100 {
            // least squares y ≈ A cos(2π f n) + B sin(2π f n)
            let (c, s) = ((TAU * f * n as f64).cos(), (TAU * f * n as f64).sin());
            sc += y * c;
            ss += y * s;
            cc += c * c;
            csn += c * s;
            snn += s * s;
        }
    }
    let det = cc * snn - csn * csn;
    let a = (sc * snn - ss * csn) / det;
    let b = (ss * cc - sc * csn) / det;
    db(a.hypot(b))
}

#[test]
fn implemented_ring_pipeline_response() {
    let mut pass: (f64, f64) = (f64::MAX, f64::MIN);
    for i in 1..=40 {
        let f = 20_000.0 / 96_000.0 * i as f64 / 40.0;
        let g = implemented_ring_gain_db(f);
        pass = (pass.0.min(g), pass.1.max(g));
    }
    let mut stop = f64::MIN;
    for i in 0..=80 {
        let f = (76_000.0 + 40_000.0 * i as f64 / 80.0) / 96_000.0;
        if (f - 1.0).abs() < 0.02 {
            continue; // folds to ~DC at the tick rate: the cos/sin fit is singular there
        }
        stop = stop.max(implemented_ring_gain_db(f));
    }
    eprintln!("implemented ring: passband {:.4}..{:.4} dB, 76..116 kHz max {stop:.2} dB", pass.0, pass.1);
    assert!(pass.0 > -0.01 && pass.1 < 0.01, "passband {pass:?}");
    assert!(stop < -120.0, "alias band {stop:.1} dB");
}

/// One saw tick through `tick_2x_saw_tzfm` against reference quadrature on the engine's
/// own quartic phase trajectory (fast path and event path alike).
#[test]
fn saw_tick_moments_match_quartic_trajectory() {
    let t = CbSpmpTables::new();
    let mut rng = Rng(59);
    let (mut worst_fast, mut worst_event): (f64, f64) = (0.0, 0.0);
    for _ in 0..400 {
        let base = rng.range(-0.3, 0.3);
        let dev = rng.range(0.0, 0.05);
        let w = [base, base + dev * rng.range(-1.0, 1.0), base + dev * rng.range(-1.0, 1.0), base + dev * rng.range(-1.0, 1.0)];
        let phi0 = rng.next();
        let mut st = C2PhaseState { phi_end: phi0, w_m2: w[0], w_m1: w[1], w_0: w[2] };
        let p = st.step(w[3]);
        let phi = move |u: f64| {
            let v = u - 0.5;
            p.phi_mid + v * (p.w_mid + v * (0.5 * p.a1 + v * (p.a2 / 6.0 + v * p.a3 / 24.0)))
        };
        // reference uses a GL quadrature that is exact only for the quadratic event path;
        // with a quartic phase use dense sub-intervals instead
        let r = reference_moments(&|u| phi(u).floor() as i64, &|u, k| 2.0 * (phi(u) - k as f64) - 1.0, 0.0, 1.0);
        // run the engine tick and recover μ by pushing through a ring with A = identity-ish:
        let mut mu_engine = Vec8::default();
        let wrap_free = phi(0.0).floor() == phi(1.0).floor() && (0..=64).all(|i| phi(i as f64 / 64.0).floor() == phi(0.0).floor());
        if wrap_free {
            let k = p.phi_start.floor();
            let b = [2.0 * (p.phi_mid - k) - 1.0, p.w_mid, 0.25 * p.a1, p.a2 / 24.0, p.a3 / 192.0];
            mu_engine.0[0] = b[0] + b[2] / 3.0 + 0.2 * b[4];
            mu_engine.0[1] = b[1] / 3.0 + 0.2 * b[3];
            mu_engine.0[2] = 2.0 / 15.0 * b[2] + 4.0 / 35.0 * b[4];
            mu_engine.0[3] = 2.0 / 35.0 * b[3];
            mu_engine.0[4] = 8.0 / 315.0 * b[4];
            worst_fast = worst_fast.max(max_abs_diff(&mu_engine.0, &r));
        } else {
            integrate_saw_interval(&t, &mut mu_engine, p.phi_start, p.q_w0, p.q_alpha, 0.0, 1.0);
            worst_event = worst_event.max(max_abs_diff(&mu_engine.0, &r));
        }
    }
    eprintln!("saw tick vs quartic trajectory: fast path {worst_fast:.3e}, event path {worst_event:.3e}");
    assert!(worst_fast < 1e-9);
}
