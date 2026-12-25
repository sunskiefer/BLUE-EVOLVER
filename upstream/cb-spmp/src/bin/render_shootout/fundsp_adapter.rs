//! FunDSP (<https://github.com/SamiPerttu/fundsp>), an independent, widely used Rust synthesis
//! library, as an external reference: its own oscillator code, unmodified, from crates.io.
//!
//! Built only with `--features external-compare`. Each engine runs at v3's 2x rate and is
//! decimated by v3's halfband, like the BLEP engines. It is fed, per sample, the exact mean
//! frequency over that sample (the Simpson integral of the law), and its phase starts at 0.
//! FunDSP's interface is f32 (frequency in, signal out). Its gain is fitted in scoring.
//!
//! By design, FunDSP's wavetables fade partials out between 20 and 22 kHz *of the table's
//! pitch*, and it reads a cross-fade of the next two tables up (4 per octave). The top partials
//! inside the 19 kHz scoring band are therefore attenuated, which is part of its score.
//!
//! Engines per case:
//! - saw (cases 1, 9): `saw()` (band-limited wavetable) and `poly_saw::<f64>()` (polyBLEP);
//! - sine (cases 2, 10): `sine::<f64>()`;
//! - pulse (case 7): `poly_pulse::<f64>()` with the duty as its width input, then the same DC
//!   balance and PAM as the case (`pam · (pulse + 1 − 2d)`);
//! - hard sync (case 5): `poly_saw::<f64>()` reset when the leader wraps;
//! - morphing triangle (case 6): `poly_pulse::<f64>()` integrated (the integrated-pulse triangle);
//! - folder (case 8): `sine::<f64>()` into the case's folder curve;
//! - FM networks (cases 3, 4, 11–13): patches of FunDSP oscillators (and `lowpole_hz` for the
//!   inertial feedback), each operator's frequency input driven by its modulators' outputs.

/// The rendered engines of one case: (engine name, output at the base rate, CPU seconds).
pub type Rendered = Vec<(&'static str, Vec<f64>, f64)>;

#[cfg(feature = "external-compare")]
pub fn render(
    idx: usize,
    n_samples: usize,
    law: &dyn Fn(f64) -> (f64, f64, f64),
    decimate: &dyn Fn(&[f64]) -> Vec<f64>,
    fs_2x: f64,
) -> Option<Rendered> {
    use fundsp::prelude::*;
    use std::time::Instant;
    let h = 1.0 / fs_2x;
    let m_total = 2 * n_samples;
    // mean frequency over 2x sample m (Simpson), and the controls at its midpoint
    let mean_hz = |m: usize| {
        let t0 = m as f64 * h;
        (law(t0).0 + 4.0 * law(t0 + 0.5 * h).0 + law(t0 + h).0) / 6.0
    };
    let run = |name: &'static str, tick: &mut dyn FnMut(usize) -> f64| {
        let t = Instant::now();
        let x: Vec<f64> = (0..m_total).map(&mut *tick).collect();
        let y = decimate(&x);
        (name, y, t.elapsed().as_secs_f64())
    };
    macro_rules! mono {
        ($node:expr, $phase:expr) => {{
            let mut n = $node.phase($phase);
            n.set_sample_rate(fs_2x);
            n.reset();
            move |m: usize| n.filter_mono(mean_hz(m) as f32) as f64
        }};
    }
    let out = match idx {
        0 | 8 | 13 => vec![
            // FunDSP's table saw is Σ (−1)^(i+1) sin(2πiθ)/i, which jumps at θ = ½: started at
            // θ = ½ it is the case's saw 2·frac(φ) − 1 (the same waveform, not only a delay,
            // which matters once the frequency is modulated)
            run("wavetable saw", &mut mono!(saw(), 0.5)),
            run("polyBLEP saw", &mut mono!(poly_saw::<f64>(), 0.0)),
        ],
        // 50 % triangle (case 15): FunDSP's band-limited wavetable triangle; ±1 pulse
        // (case 16): its polyBLEP pulse
        // its table triangle is 0 rising at θ = 0 (peak at ¼); ours is −1 at φ = 0: θ = φ − ¼
        14 => vec![run("wavetable triangle", &mut mono!(triangle(), 0.75))],
        15 => {
            let mut n = poly_pulse::<f64>().phase(0.0);
            n.set_sample_rate(fs_2x);
            n.reset();
            let mut tick = |m: usize| {
                let (_, d, _) = law((m as f64 + 0.5) * h);
                n.tick(&[mean_hz(m) as f32, d as f32].into())[0] as f64
            };
            vec![run("polyBLEP pulse", &mut tick)]
        }
        1 | 9 => vec![run("sine", &mut mono!(sine::<f64>(), 0.0))],
        6 => {
            let mut n = poly_pulse::<f64>().phase(0.0);
            n.set_sample_rate(fs_2x);
            n.reset();
            let mut tick = |m: usize| {
                let (_, d, pam) = law((m as f64 + 0.5) * h);
                let p = n.tick(&[mean_hz(m) as f32, d as f32].into())[0] as f64;
                pam * (p + 1.0 - 2.0 * d)
            };
            vec![run("polyBLEP pulse", &mut tick)]
        }
        // hard sync (case 5): FunDSP's polyBLEP saw, reset (`reset()`, phase 0) on the sample
        // where the leader's phase crosses an integer in either direction: the common
        // reset-on-wrap sync, with no correction of the reset's own jump
        4 | 16 => {
            let mut n = poly_saw::<f64>().phase(0.0);
            n.set_sample_rate(fs_2x);
            n.reset();
            let mut lead = 0.0_f64;
            let mut tick = |m: usize| {
                let t0 = m as f64 * h;
                let l0 = lead;
                lead += (super::lead_of(idx, t0) + 4.0 * super::lead_of(idx, t0 + 0.5 * h) + super::lead_of(idx, t0 + h)) / 6.0 * h;
                if lead.floor() != l0.floor() {
                    n.reset();
                }
                lead = lead.rem_euclid(1.0);
                n.filter_mono(mean_hz(m) as f32) as f64
            };
            vec![run("polyBLEP saw, reset sync", &mut tick)]
        }
        // variable-symmetry triangle (case 6): the classic integrated-pulse triangle. FunDSP's
        // polyBLEP pulse with the symmetry as its width, scaled to the triangle's slopes
        // (2/s rising, −2/(1−s) falling, in cycles) and integrated, with a 1.5 Hz leak
        5 => {
            let mut n = poly_pulse::<f64>().phase(0.0);
            n.set_sample_rate(fs_2x);
            n.reset();
            let mut tri = -1.0_f64;
            let leak = 1.0 - std::f64::consts::TAU * 1.5 / fs_2x;
            let mut tick = |m: usize| {
                let (_, sym, _) = law((m as f64 + 0.5) * h);
                let f = mean_hz(m);
                let p = n.tick(&[f as f32, sym as f32].into())[0] as f64;
                let out = tri;
                let (a, b) = (1.0 / sym + 1.0 / (1.0 - sym), 1.0 / sym - 1.0 / (1.0 - sym));
                tri = leak * tri + (a * p + b) * f * h;
                out
            };
            vec![run("integrated polyBLEP pulse triangle", &mut tick)]
        }
        // Buchla-259-style folder on a through-zero-FM sine: FunDSP's sine, then the case's
        // own folder curve (the shaper is the case's definition, not an oscillator)
        7 => {
            let mut n = sine::<f64>().phase(0.0);
            n.set_sample_rate(fs_2x);
            n.reset();
            let mut tick = |m: usize| {
                let (_, drive, bias) = law((m as f64 + 0.5) * h);
                let y = n.filter_mono(mean_hz(m) as f32) as f64;
                cb_spmp_handover::buchla259_fold_scalar(drive * y + bias)
            };
            vec![run("sine + folder", &mut tick)]
        }
        // the FM networks as FunDSP patches: each operator is a FunDSP oscillator whose
        // frequency input is the carrier frequency plus the modulators' outputs (FunDSP's
        // frequency-input FM is the same law, φ' = f + d·sin 2πφ_mod, as the case's ODE)
        10 => {
            let mut ops: [_; 4] = std::array::from_fn(|_| {
                let mut n = sine::<f64>().phase(0.0);
                n.set_sample_rate(fs_2x);
                n.reset();
                n
            });
            let mut tick = |m: usize| {
                let t = (m as f64 + 0.5) * h;
                let (f, tt, ttm) = super::SEQ11.locate(t, t);
                let e: [f64; 3] = std::array::from_fn(|i| super::ENV11[i].at(tt, ttm));
                let [a, b, c, d] = &mut ops;
                let yd = d.filter_mono((5.015 * f) as f32) as f64;
                let yc = c.filter_mono((3.51 * f + 6.0 * f * e[2] * yd) as f32) as f64;
                let yb = b.filter_mono((2.0 * f + 10.0 * f * e[1] * yc) as f32) as f64;
                a.filter_mono((f + 18.0 * f * e[0] * yb) as f32) as f64
            };
            vec![run("4-op sine FM patch", &mut tick)]
        }
        // the phase-difference ring: sin(φ_i − φ_j) from quadrature pairs (sine nodes at
        // phase 0 and ¼ on the same frequency input); out ½ saw A (polyBLEP) + ½ sine C
        11 => {
            let osc = |p: f32| {
                let mut n = sine::<f64>().phase(p);
                n.set_sample_rate(fs_2x);
                n.reset();
                n
            };
            let mut sn: [_; 3] = std::array::from_fn(|_| osc(0.0));
            let mut cs: [_; 3] = std::array::from_fn(|_| osc(0.25));
            let mut saw_a = poly_saw::<f64>().phase(0.0);
            saw_a.set_sample_rate(fs_2x);
            saw_a.reset();
            let (mut fa, mut fb, mut fc) = (220.0, 331.7, 497.3);
            let mut tick = |m: usize| {
                let t = (m as f64 + 0.5) * h;
                let freqs = [fa, fb, fc];
                let s: [f64; 3] = std::array::from_fn(|i| sn[i].filter_mono(freqs[i] as f32) as f64);
                let c: [f64; 3] = std::array::from_fn(|i| cs[i].filter_mono(freqs[i] as f32) as f64);
                let saw = saw_a.filter_mono(fa as f32) as f64;
                let out = 0.5 * saw + 0.5 * s[2];
                // the next sample's frequencies from this sample's phases
                let (lvl, tt, _) = super::SEQ12.locate(t, t);
                let d = 1200.0 * lvl * (0.4 + 0.6 * (-tt / 0.15).exp());
                let sd = |i: usize, j: usize| s[i] * c[j] - c[i] * s[j];
                fa = 220.0 + d * sd(2, 0);
                fb = 331.7 + 0.8 * d * sd(0, 1);
                fc = 497.3 + 0.65 * d * sd(1, 2);
                out
            };
            vec![run("3-op ring patch", &mut tick)]
        }
        // inertial self-TZFM saw (case 3): as case 13 below with β = 14·480·progress, out saw
        2 => {
            let dur = n_samples as f64 / (fs_2x / 2.0);
            let mut n = sine::<f64>().phase(0.0);
            let mut saw_n = poly_saw::<f64>().phase(0.0);
            let mut lp = lowpole_hz::<f64>(fs_2x / (std::f64::consts::TAU * 2.5));
            for x in [&mut n as &mut dyn AudioUnit, &mut saw_n, &mut lp] {
                x.set_sample_rate(fs_2x);
                x.reset();
            }
            let mut p = 0.0;
            let mut tick = |m: usize| {
                let t = (m as f64 + 0.5) * h;
                let beta = 14.0 * (t / dur).clamp(0.0, 1.0) * 480.0;
                let freq = (480.0 + super::lorentz(p)) as f32;
                let y = n.filter_mono(freq) as f64;
                let w = saw_n.filter_mono(freq) as f64;
                p = lp.filter_mono((beta * y) as f32) as f64;
                w
            };
            vec![run("self-FM patch", &mut tick)]
        }
        // cross-TZFM saw pair (case 4): two sine/saw pairs, each sine driving the other's
        // frequency input; out ½ saw A + ½ saw B
        3 => {
            let dur = n_samples as f64 / (fs_2x / 2.0);
            let mk_s = || {
                let mut n = sine::<f64>().phase(0.0);
                n.set_sample_rate(fs_2x);
                n.reset();
                n
            };
            let mk_w = || {
                let mut n = poly_saw::<f64>().phase(0.0);
                n.set_sample_rate(fs_2x);
                n.reset();
                n
            };
            let (mut sa, mut sb, mut wa, mut wb) = (mk_s(), mk_s(), mk_w(), mk_w());
            let (mut fa, mut fb) = (523.25, 783.99);
            let mut tick = |m: usize| {
                let t = (m as f64 + 0.5) * h;
                let ya = sa.filter_mono(fa as f32) as f64;
                let yb = sb.filter_mono(fb as f32) as f64;
                let out = 0.5 * wa.filter_mono(fa as f32) as f64 + 0.5 * wb.filter_mono(fb as f32) as f64;
                let d = 16_000.0 * (t / dur).clamp(0.0, 1.0);
                fa = 523.25 + d * yb;
                fb = 783.99 + 0.85 * d * ya;
                out
            };
            vec![run("cross-FM patch", &mut tick)]
        }
        // inertial self-feedback FM: the sine's output through a FunDSP one-pole lowpass
        // (τ_d = 2.5 2x samples) and the case's Lorentz limiter back into its frequency;
        // out ½ sine + ½ saw (polyBLEP) on the same frequency input
        12 => {
            let mut n = sine::<f64>().phase(0.0);
            let mut saw_n = poly_saw::<f64>().phase(0.0);
            let fc = fs_2x / (std::f64::consts::TAU * 2.5);
            let mut lp = lowpole_hz::<f64>(fc);
            for x in [&mut n as &mut dyn AudioUnit, &mut saw_n, &mut lp] {
                x.set_sample_rate(fs_2x);
                x.reset();
            }
            let mut p = 0.0;
            let mut tick = |m: usize| {
                let t = (m as f64 + 0.5) * h;
                let (f, tt, ttm) = super::SEQ13.locate(t, t);
                let beta = 0.92 * f * super::ENV13.at(tt, ttm);
                let freq = (f + super::lorentz(p)) as f32;
                let y = n.filter_mono(freq) as f64;
                let w = saw_n.filter_mono(freq) as f64;
                p = lp.filter_mono((beta * y) as f32) as f64;
                0.5 * y + 0.5 * w
            };
            vec![run("feedback FM patch", &mut tick)]
        }
        _ => return None,
    };
    Some(out)
}

#[cfg(not(feature = "external-compare"))]
pub fn render(
    _idx: usize,
    _n_samples: usize,
    _law: &dyn Fn(f64) -> (f64, f64, f64),
    _decimate: &dyn Fn(&[f64]) -> Vec<f64>,
    _fs_2x: f64,
) -> Option<Rendered> {
    None
}
