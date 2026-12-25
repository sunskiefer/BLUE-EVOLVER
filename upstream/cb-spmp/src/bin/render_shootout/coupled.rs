//! Coupled-mode thru-zero voice: two saw oscillators that exchange energy like the two
//! levels of a driven two-mode system, rendered by CB-SPMP v3 and by the popular methods,
//! all scored against a 4096x reference (`COUPLED=1`).
//!
//! The voice is the linear two-mode system `z' = 2πi·H(t)·z` with
//!
//! ```text
//! H = [ f0 + Δ/2 − iγ      κ        ]
//!     [      κ        f0 − Δ/2 + iγ ]
//! ```
//!
//! (Hz). Writing `z_j = c_j·e^{2πiφ_j}` with the bare phases `φ_j' = f0 ± Δ/2` (thru-zero
//! when `f0 ± Δ/2` changes sign), the amplitudes `c_j` vary slowly. Each mode sounds as a saw
//! on its **full** phase `Φ_j = φ_j + arg(c_j)/2π` (which carries the frequency shifts the
//! coupling causes: the avoided crossing, the split `f0 ± κ` of the coupled modes), weighted
//! by its share of the energy: `y = Σ_j |c_j|²/(|c_1|² + |c_2|²) · saw(Φ_j)`.
//!
//! Two performance controls come out of the dynamics:
//!
//! * **sweep speed (Landau–Zener):** when the detuning `Δ` crosses zero, the energy stays in
//!   its mode with probability `exp(−4π²κ²/|dΔ/dt|)`: a slow sweep follows the avoided
//!   crossing (the heard pitch turns back), a fast one jumps it (the pitch sweeps through);
//! * **loop direction (exceptional point):** with gain/loss `γ`, the eigenfrequencies merge
//!   at `Δ = 0, γ = κ`; driving `(Δ, γ)` round a loop that encloses that point ends, whatever
//!   the state it started from, in the coupled mode at `f0 − κ` (anticlockwise in the
//!   `(Δ, γ)` plane) or `f0 + κ` (clockwise).
//!
//! The amplitude ODE in the frame of the bare phases (`θ = 2π(φ_2 − φ_1)`):
//! `c_1' = 2πiκ e^{iθ} c_2 + 2πγ c_1`, `c_2' = 2πiκ e^{−iθ} c_1 − 2πγ c_2` (the references
//! integrate this form; v3 uses the equivalent frame of the common pitch, see [`render_v3`]).

use super::*;

pub struct Scene {
    pub slug: &'static str,
    pub desc: &'static str,
}

pub const SCENES: [Scene; 5] = [
    Scene { slug: "c1_lz_sweep_speed", desc: "Two coupled saws at 330 Hz (pitches 330 +- 300 Hz), coupling 25 Hz; the detuning crosses zero at a rate rising 0.75 -> 40 sweeps/s: the pitch turns back at the avoided crossing (slow), then sweeps through it (fast)" },
    Scene { slug: "c2_lz_sweep_tzfm", desc: "c1 plus deep TZFM of the common pitch (287.3 Hz modulator, deviation 0 -> 2.4 kHz)" },
    Scene { slug: "c3_ep_loop_ccw", desc: "Two coupled saws at 220 Hz (pitches 220 +- 125 Hz), coupling 40 Hz; (detuning, gain/loss 0 -> 44 Hz) driven anticlockwise round the exceptional point, 4 loops/s: each loop ends in the coupled mode at f0 - 40 Hz" },
    Scene { slug: "c4_ep_loop_cw", desc: "c3 driven clockwise: the same path ends each loop in the coupled mode at f0 + 40 Hz" },
    Scene { slug: "c5_ep_loop_cw_tzfm", desc: "c4 plus deep TZFM of the common pitch (173.9 Hz modulator, deviation 0 -> 2 kHz)" },
];

/// `(f0, Δ, γ, κ)` in Hz at time `t` s of a `dur` s scene.
pub fn controls(scene: usize, t: f64, dur: f64) -> (f64, f64, f64, f64) {
    let (d, g, k) = coupling(scene, t, dur);
    (pitch(scene, t, dur), d, g, k)
}

/// The common pitch `f0` (Hz), with its TZFM.
pub fn pitch(scene: usize, t: f64, dur: f64) -> f64 {
    let prog = (t / dur).clamp(0.0, 1.0);
    match scene {
        0 | 1 => {
            let dev = if scene == 1 { depth() * 2400.0 * prog } else { 0.0 };
            330.0 + dev * (TAU * 287.3 * t).sin()
        }
        _ => {
            let dev = if scene == 4 { depth() * 2000.0 * prog } else { 0.0 };
            220.0 + dev * (TAU * 173.9 * t).sin()
        }
    }
}

/// The detuning, gain/loss and coupling `(Δ, γ, κ)` (Hz).
pub fn coupling(scene: usize, t: f64, dur: f64) -> (f64, f64, f64) {
    match scene {
        0 | 1 => {
            // sweep phase ψ with rate r(t) = 0.75·(40/0.75)^(t/dur): ψ = ∫r; Δ starts at its
            // maximum, far from the crossing
            let (r0, r1) = (0.75_f64, 40.0_f64);
            let k = (r1 / r0).ln() / dur;
            let psi = r0 * ((k * t).exp() - 1.0) / k;
            (600.0 * (TAU * psi).cos(), 0.0, 25.0)
        }
        _ => {
            // the loop Δ = D sin θ, γ = 0.55·κ(1 − cos θ) encloses the exceptional point (0, κ)
            // and starts and ends each turn at the passive point (0, 0). The loop's net gain
            // (about e^23 between the modes) picks the end mode to 99.3% of the energy while
            // keeping the trajectory well conditioned: much more gain also amplifies the
            // rounding of the losing mode's share, and with it the phase it hands on
            let dir = if scene == 2 { 1.0 } else { -1.0 };
            let th = dir * 4.0 * t;
            let kappa = 40.0;
            (250.0 * (TAU * th).sin(), 0.55 * kappa * (1.0 - (TAU * th).cos()), kappa)
        }
    }
}

/// `dy/dt` (per second) of the state `[φ1, φ2, Re c1, Im c1, Re c2, Im c2]`.
pub fn rhs(scene: usize, t: f64, dur: f64, y: &[f64; 6]) -> [f64; 6] {
    let (f0, d, g, k) = controls(scene, t, dur);
    let (sn, cs) = (TAU * (y[1] - y[0])).sin_cos();
    // e^{iθ} c2 and e^{−iθ} c1
    let (p, q) = (cs * y[4] - sn * y[5], sn * y[4] + cs * y[5]);
    let (r, s) = (cs * y[2] + sn * y[3], -sn * y[2] + cs * y[3]);
    [
        f0 + 0.5 * d,
        f0 - 0.5 * d,
        TAU * (-k * q + g * y[2]),
        TAU * (k * p + g * y[3]),
        TAU * (-k * s - g * y[4]),
        TAU * (k * r - g * y[5]),
    ]
}

/// Mode weights `|c_j|²/Σ|c|²`.
fn weights(x1: f64, y1: f64, x2: f64, y2: f64) -> (f64, f64) {
    let (p1, p2) = (x1 * x1 + y1 * y1, x2 * x2 + y2 * y2);
    let n = p1 + p2;
    (p1 / n, p2 / n)
}

/// `x` shifted by the integer that brings it nearest `prev` (cycles).
fn unwrap_to(prev: f64, x: f64) -> f64 {
    x + (prev - x).round()
}

/// Full phases `Φ_j = φ_j + arg(c_j)/2π` of a state, unwrapped against `prev`.
fn full_phases(y: &[f64; 6], prev: [f64; 2]) -> [f64; 2] {
    [
        unwrap_to(prev[0], y[0] + y[3].atan2(y[2]) / TAU),
        unwrap_to(prev[1], y[1] + y[5].atan2(y[4]) / TAU),
    ]
}

const START: [f64; 6] = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

/// Rescales the amplitudes when gain/loss has moved their norm far from 1 (the system is
/// linear in them, and the output depends only on their ratios).
fn renorm(y: &mut [f64], comp: &mut [f64], from: usize) {
    let n = y[from..].iter().map(|v| v * v).sum::<f64>().sqrt();
    if !(1e-40..=1e40).contains(&n) {
        y[from..].iter_mut().for_each(|v| *v /= n);
        comp[from..].iter_mut().for_each(|v| *v /= n);
    }
}


/// Ticks per amplitude block of [`render_v3`].
const BLOCK: usize = 32;

/// Bound on the interpolation error of a block segment, in output units: `2·w·|δ arg|`
/// (a phase error moves the saw by twice its weight) and `|δw|`.
const FIT_TOL: f64 = 1e-12;

/// Halvings allowed below one ODE piece (down to 1/1024 block = 1/32 tick).
const FIT_MAX_DEPTH: u32 = 10;

/// A stretch `[a, b]` of a block (block coordinates) on which each mode's `arg(c̃_j)/2π` and
/// energy weight are degree-6 interpolants.
struct Seg {
    a: f64,
    b: f64,
    depth: u32,
    arg: [PhasePoly; 2],
    w: [PhasePoly; 2],
}

/// Interpolates `arg(c̃_j)/2π` (unwrapped from `arg_ref`) and the weights on `[a, b]` of the
/// amplitude piece `p`, checks them between the nodes and at the ends, and halves the
/// stretch until they meet [`FIT_TOL`]. `arg_ref` ends as the unwrapped args at `b`.
fn fit(p: &[PhasePoly; 4], a: f64, b: f64, depth: u32, arg_ref: &mut [f64; 2], segs: &mut Vec<Seg>) {
    let arg_at = |m: usize, u: f64| p[2 * m + 1].eval(u).atan2(p[2 * m].eval(u)) / TAU;
    let w_at = |u: f64| weights(p[0].eval(u), p[1].eval(u), p[2].eval(u), p[3].eval(u));
    let arg: [PhasePoly; 2] = std::array::from_fn(|m| {
        let last = std::cell::Cell::new(unwrap_to(arg_ref[m], arg_at(m, a)));
        PhasePoly::interp(
            &|u: f64| {
                let x = unwrap_to(last.get(), arg_at(m, u));
                last.set(x);
                x
            },
            a,
            b,
        )
    });
    let w0 = PhasePoly::interp(&|u: f64| w_at(u).0, a, b);
    let mut w1 = w0;
    w1.c = w0.c.map(|x| -x);
    w1.c[0] += 1.0;
    // the ends and the midpoints between the 7 Gauss nodes
    let nodes = [0.025446043828620737, 0.12923440720030277, 0.2970774243113014, 0.5, 0.7029225756886985, 0.8707655927996972, 0.9745539561713792];
    let mut err = 0.0_f64;
    let mut check = |u: f64| {
        let w = w_at(u);
        err = err.max((w0.eval(u) - w.0).abs());
        for (m, wm) in [w.0, w.1].into_iter().enumerate() {
            let pa = arg[m].eval(u);
            err = err.max(2.0 * wm * (unwrap_to(pa, arg_at(m, u)) - pa).abs());
        }
    };
    check(a);
    check(b);
    for k in 0..6 {
        check(a + (b - a) * 0.5 * (nodes[k] + nodes[k + 1]));
    }
    if err > FIT_TOL && depth < FIT_MAX_DEPTH {
        let mid = 0.5 * (a + b);
        fit(p, a, mid, depth + 1, arg_ref, segs);
        fit(p, mid, b, depth + 1, arg_ref, segs);
        return;
    }
    for m in 0..2 {
        let pa = arg[m].eval(b);
        arg_ref[m] = unwrap_to(pa, arg_at(m, b));
    }
    segs.push(Seg { a, b, depth, arg, w: [w0, w1] });
}

/// CB-SPMP v3. In the frame turning at the common pitch, `z = e^{2πiφ̄}·c̃` with
/// `φ̄' = f0`, the amplitudes obey `c̃' = 2πi·(H − f0)·c̃`, whose coefficients are the slow
/// controls alone (`Δ, γ, κ`: no pitch, no TZFM), and the full phases are
/// `Φ_j = φ̄ + arg(c̃_j)/2π` (the bare phases `φ̄ ± (φ_2 − φ_1)/2` and the frame turn
/// cancel). So one [`PhaseClock`] carries the pitch (and its TZFM) tick by tick, and the
/// amplitudes are collocated once per [`BLOCK`] ticks (their fastest motion, the coupled
/// beat at a few hundred Hz, turns about a radian per block: one degree-7 collocation is
/// within 1e-13 of the state inside the block and at rounding at its end); per block, each
/// mode's `arg(c̃_j)/2π` and weight are degree-6 interpolants on stretches halved until
/// they meet [`FIT_TOL`], and per tick the two weighted saws are projected exactly in one
/// pass ([`exact::project_saw_mix_poly`]).
pub fn render_v3(scene: usize, n_samples: usize, filt: &V3Filter) -> Vec<f64> {
    let dur = n_samples as f64 / FS_BASE;
    let bf = BLOCK as f64;
    let mut st = V3Stream::default();
    let mut out = Vec::with_capacity(n_samples);
    let mut osc = OdeOsc::<4>::new([1.0, 0.0, 0.0, 0.0], [false; 4]);
    let mut clk = PhaseClock::default();
    let sp = [(0.0, 1.0)];
    let mut g: Vec<PhasePoly> = Vec::with_capacity(4);
    let mut pieces: Vec<[PhasePoly; 4]> = Vec::with_capacity(16);
    let mut segs: Vec<Seg> = Vec::with_capacity(64);
    let mut arg_ref = [0.0_f64; 2];
    let mut fit_depth = 0u32;
    let law = |t: f64| pitch(scene, t / FS_2X, dur) / FS_2X;
    // the amplitude ODE in block time (one unit = BLOCK ticks)
    let fblk = |tau: f64, c: &[f64; 4]| {
        let (d, gm, k) = coupling(scene, tau * bf / FS_2X, dur);
        let (s, h) = (TAU * bf / FS_2X, 0.5 * d);
        [
            s * (-h * c[1] + gm * c[0] - k * c[3]),
            s * (h * c[0] + gm * c[1] + k * c[2]),
            s * (-k * c[1] + h * c[3] - gm * c[2]),
            s * (k * c[0] - h * c[2] - gm * c[3]),
        ]
    };
    for j in 0..2 * n_samples {
        let mut mu = [0.0; MOMENTS];
        if j >= 1 {
            let ti = j - 1;
            let t0 = ti as f64;
            let k = ti % BLOCK;
            if k == 0 {
                osc.tick_into((ti / BLOCK) as f64, &sp, &fblk, &mut pieces);
                segs.clear();
                // start at the depth the last block needed (the beat between the modes
                // changes slowly), and every 8 blocks try one level coarser
                let start = if (ti / BLOCK).is_multiple_of(8) { fit_depth.saturating_sub(1) } else { fit_depth };
                for p in &pieces {
                    let (a, b) = p[0].domain();
                    let n = 1usize << start;
                    for i in 0..n {
                        let (sa, sb) = (a + (b - a) * i as f64 / n as f64, a + (b - a) * (i + 1) as f64 / n as f64);
                        fit(p, sa, sb, start, &mut arg_ref, &mut segs);
                    }
                }
                fit_depth = segs.iter().map(|s| s.depth).min().unwrap_or(0);
                renorm(&mut osc.y, &mut osc.comp, 0);
                // integer turns of the args leave the saws unchanged: keep them small
                arg_ref.iter_mut().for_each(|r| *r -= r.floor());
            }
            clk.pieces_into(t0, &sp, &law, &mut g);
            let bare = g[0];
            let kf = k as f64;
            let (ta, tb) = (kf / bf, (kf + 1.0) / bf);
            for s in segs.iter().filter(|s| s.b > ta && s.a < tb) {
                let (ua, ub) = ((s.a.max(ta) - ta) * bf, (s.b.min(tb) - ta) * bf);
                let il = 1.0 / (ub - ua);
                // a block polynomial in tick coordinates, then on [ua, ub]
                let to_tick = |p: &PhasePoly| PhasePoly { c: p.c, a: p.a * bf - kf, inv_l: p.inv_l / bf }.on_domain(ua, il);
                let base = if ua == 0.0 && ub == 1.0 { bare } else { bare.on_domain(ua, il) };
                let w0 = to_tick(&s.w[0]);
                let mut w1 = w0;
                w1.c = w0.c.map(|x| -x);
                w1.c[0] += 1.0;
                let mut terms = [(base, w0), (base, w1)];
                for (m, t) in terms.iter_mut().enumerate() {
                    let ar = to_tick(&s.arg[m]);
                    for i in 0..8 {
                        t.0.c[i] += ar.c[i];
                    }
                }
                exact::project_saw_mix_poly(&terms, ua, ub, &mut mu);
            }
        }
        if let Some(v) = st.push(filt, &mu) {
            out.push(0.85 * v);
        }
    }
    if osc.recoveries > 0 {
        eprintln!("  {}: {} ODE recoveries", SCENES[scene].slug, osc.recoveries);
    }
    out
}

/// One RK4 step of `h` s from `t`.
fn rk4(scene: usize, t: f64, h: f64, dur: f64, y: &mut [f64; 6], yc: &mut [f64; 6]) {
    let f = |t: f64, z: &[f64; 6]| rhs(scene, t, dur, z);
    let k1 = f(t, y);
    let k2 = f(t + 0.5 * h, &std::array::from_fn(|i| y[i] + 0.5 * h * k1[i]));
    let k3 = f(t + 0.5 * h, &std::array::from_fn(|i| y[i] + 0.5 * h * k2[i]));
    let k4 = f(t + h, &std::array::from_fn(|i| y[i] + h * k3[i]));
    for i in 0..6 {
        kahan_add(&mut y[i], &mut yc[i], h / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]));
    }
}

/// Wraps the bare phases and the full phases by the same integers (keeps them small).
fn wrap(y: &mut [f64; 6], full: &mut [f64; 2]) {
    for i in 0..2 {
        let k = y[i].floor();
        y[i] -= k;
        full[i] -= k;
        let kf = full[i].floor();
        full[i] -= kf;
    }
}

/// The scene at `r.os`x: RK4 per sub-tick, every sub-tick holding each mode's saw's exact
/// mean over the sub-tick (full phase linear across it) times the mode's mean energy weight
/// (trapezoid), decimated by the reference's Kaiser FIR. At `os = 2` this is first-order ADAA.
pub fn render_reference(scene: usize, n_samples: usize, r: &Reference) -> Vec<f64> {
    let (os, fir) = (r.os, &r.fir);
    let fs_os = FS_BASE * os as f64;
    let h = 1.0 / fs_os;
    let dur = n_samples as f64 / FS_BASE;
    let ring_len = fir.len().next_power_of_two();
    let mut hist = vec![0.0_f64; ring_len];
    let mut wr = 0usize;
    let (mut y, mut yc) = (START, [0.0; 6]);
    let mut full = full_phases(&y, [0.0; 2]);
    let saw_mean = |p0: f64, p1: f64| sample(&antideriv::saw, &saw_at, p0, p1, true);
    let mut out = Vec::with_capacity(n_samples);
    for n in 0..n_samples {
        for sub in 0..os {
            let t = (n * os + sub) as f64 * h;
            let (y0, f0) = (y, full);
            rk4(scene, t, h, dur, &mut y, &mut yc);
            full = full_phases(&y, f0);
            let (a1, a2) = weights(y0[2], y0[3], y0[4], y0[5]);
            let (b1, b2) = weights(y[2], y[3], y[4], y[5]);
            let v = 0.5 * (a1 + b1) * saw_mean(f0[0], full[0]) + 0.5 * (a2 + b2) * saw_mean(f0[1], full[1]);
            wrap(&mut y, &mut full);
            renorm(&mut y, &mut yc, 2);
            hist[wr] = v;
            wr = (wr + 1) & (ring_len - 1);
        }
        let latest = (wr + ring_len - 1) & (ring_len - 1);
        let n_taps = fir.len();
        let center = (n_taps - 1) / 2;
        let mut acc = 0.0;
        for k in 0..center {
            let s1 = hist[(latest + ring_len - k) & (ring_len - 1)];
            let s2 = hist[(latest + ring_len - (n_taps - 1 - k)) & (ring_len - 1)];
            acc = fir[k].mul_add(s1 + s2, acc);
        }
        out.push(0.85 * fir[center].mul_add(hist[(latest + ring_len - center) & (ring_len - 1)], acc));
    }
    out
}

/// A BLEP method at 2x: the ODE by RK4 on 32 steps per sample (so only the anti-aliasing is
/// compared), each mode's saw corrected at its wraps on the sample's quadratic full phase,
/// the correction and the sample scaled by the mode's weight, decimated by v3's halfband.
pub fn render_blep(scene: usize, n_samples: usize, b: &blep::Blep, filt: &V3Filter) -> Vec<f64> {
    let dur = n_samples as f64 / FS_BASE;
    let m_total = 2 * n_samples;
    let hs = 1.0 / (FS_2X * 32.0);
    let mut x = vec![0.0; m_total];
    let (mut y, mut yc) = (START, [0.0; 6]);
    let mut full = full_phases(&y, [0.0; 2]);
    let saw_w = |q: f64| saw_at(q);
    let saw_dw = |_: f64| 2.0;
    let saw = blep::Wave { w: &saw_w, dw: &saw_dw, levels: &[0.0] };
    for m in 1..m_total {
        let t0 = (m - 1) as f64 / FS_2X;
        let f0 = full;
        let mut fm = full;
        let mut wm = (0.0, 0.0);
        for s in 0..32 {
            rk4(scene, t0 + s as f64 * hs, hs, dur, &mut y, &mut yc);
            full = full_phases(&y, full);
            if s == 15 {
                fm = full;
                wm = weights(y[2], y[3], y[4], y[5]);
            }
        }
        let w1 = weights(y[2], y[3], y[4], y[5]);
        for (i, (am, a1)) in [(wm.0, w1.0), (wm.1, w1.1)].into_iter().enumerate() {
            blep::correct_segment(b, &mut x, m, 0.0, 1.0, f0[i], fm[i], full[i], &saw, am);
            x[m] += a1 * saw_at(full[i]);
        }
        wrap(&mut y, &mut full);
        renorm(&mut y, &mut yc, 2);
    }
    decimate_like_v3(&x, filt, n_samples)
}

/// Energy share of mode 1 at each output sample (for the report), from RK4 at 64x.
pub fn mode1_share(scene: usize, n_samples: usize) -> Vec<f64> {
    let dur = n_samples as f64 / FS_BASE;
    let hs = 1.0 / (FS_BASE * 64.0);
    let (mut y, mut yc) = (START, [0.0; 6]);
    let mut out = Vec::with_capacity(n_samples);
    for n in 0..n_samples {
        for s in 0..64 {
            rk4(scene, n as f64 / FS_BASE + s as f64 * hs, hs, dur, &mut y, &mut yc);
        }
        renorm(&mut y, &mut yc, 2);
        out.push(weights(y[2], y[3], y[4], y[5]).0);
    }
    out
}

/// Renders every scene with every engine, scores them against the 4096x reference and
/// writes the WAVs and `docs/coupled_results.csv`.
pub fn run(filt: &V3Filter, out_dir: &Path) -> std::io::Result<()> {
    let truth = Reference::new(std::env::var("TRUTH_OS").ok().and_then(|v| v.parse().ok()).unwrap_or(4096), true);
    let adaa2 = Reference::new(2, true);
    let n_samples = 96_000usize;
    let nfft = 1 << 17;
    let g_v3: Vec<f64> = (0..nfft / 2)
        .map(|k| {
            let f = k as f64 * FS_BASE / nfft as f64;
            if f <= BAND_HZ.1 + 100.0 { filt.gain(f / FS_2X) } else { 1.0 }
        })
        .collect();
    let g_hb: Vec<f64> = (0..nfft / 2)
        .map(|k| {
            let f = k as f64 * FS_BASE / nfft as f64;
            let (re, im) = filt.hb_response(f / FS_2X);
            if f <= BAND_HZ.1 + 100.0 { (re * re + im * im).sqrt() } else { 1.0 }
        })
        .collect();
    let (poly, sincb) = (blep::Blep::poly(), blep::Blep::sinc());
    let g_truth = truth.gain(nfft);
    let g_adaa = adaa2.gain(nfft);
    let only: Option<Vec<usize>> = std::env::var("COUPLED_SCENES").ok().map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect());
    let selected: Vec<usize> = (0..SCENES.len()).filter(|i| only.as_ref().is_none_or(|o| o.contains(&(i + 1)))).collect();
    println!("Coupled-mode voice: {} scenes against a {}x reference...", selected.len(), truth.os);
    // v3 alone, one scene at a time: its CPU time is a single-thread figure
    let mut v3s: Vec<Option<(Vec<f64>, f64)>> = (0..SCENES.len()).map(|_| None).collect();
    for &s in &selected {
        let t = Instant::now();
        let v3 = render_v3(s, n_samples, filt);
        v3s[s] = Some((v3, t.elapsed().as_secs_f64()));
    }
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|sc| {
        for (s, v) in v3s.iter_mut().enumerate().filter_map(|(s, v)| v.take().map(|v| (s, v))) {
            let (truth, adaa2, poly, sincb, results) = (&truth, &adaa2, &poly, &sincb, &results);
            sc.spawn(move || {
                let (v3, cpu) = v;
                let r = (
                    s,
                    v3,
                    cpu,
                    render_reference(s, n_samples, truth),
                    render_reference(s, n_samples, adaa2),
                    render_blep(s, n_samples, poly, filt),
                    render_blep(s, n_samples, sincb, filt),
                );
                println!("  -> rendered {}", SCENES[s].slug);
                results.lock().unwrap().push(r);
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|r| r.0);
    let mut csv = String::from("scene,slug,v3,adaa2,polyblep2,sincblep2,cpu_v3,mode1_share_min,mode1_share_max\n");
    for (s, v3, cpu, tr, ad, pb, sb) in &results {
        let slug = SCENES[*s].slug;
        let ex = compare(v3, &g_v3, tr, &g_truth.1, nfft, true);
        let sa = compare(ad, &g_adaa.1, tr, &g_truth.1, nfft, true).snr_full_db;
        let sp = compare(pb, &g_hb, tr, &g_truth.1, nfft, true).snr_full_db;
        let ss = compare(sb, &g_hb, tr, &g_truth.1, nfft, true).snr_full_db;
        let share = mode1_share(*s, n_samples);
        fs::write(out_dir.join(format!("{slug}_mode1_share.txt")), share.iter().map(|v| format!("{v:.6}\n")).collect::<String>())?;
        let (lo, hi) = share.iter().fold((1.0_f64, 0.0_f64), |(a, b), &v| (a.min(v), b.max(v)));
        println!("  {slug}: {}", SCENES[*s].desc);
        println!(
            "  {slug}: v3 {:.1} dB | ADAA 2x {sa:.1} | polyBLEP 2x {sp:.1} | sinc-BLEP 2x {ss:.1} | v3 CPU {cpu:.2} s | mode-1 share {lo:.3}..{hi:.3}",
            ex.snr_full_db
        );
        csv.push_str(&format!("{},{slug},{:.1},{sa:.1},{sp:.1},{ss:.1},{cpu:.2},{lo:.4},{hi:.4}\n", s + 1, ex.snr_full_db));
        let peak_all = peak(tr).max(1e-9);
        let norm = |x: &[f64]| x.iter().map(|v| v / peak_all * 0.9).collect::<Vec<f64>>();
        write_wav_f32(&out_dir.join(format!("{slug}_reference_4096x.wav")), &norm(tr), 48_000)?;
        write_wav_f32(&out_dir.join(format!("{slug}_cb_spmp_v3.wav")), &norm(v3), 48_000)?;
        write_wav_f32(&out_dir.join(format!("{slug}_adaa_2x.wav")), &norm(ad), 48_000)?;
        write_wav_f32(&out_dir.join(format!("{slug}_polyblep_2x.wav")), &norm(pb), 48_000)?;
        write_wav_f32(&out_dir.join(format!("{slug}_sincblep_2x.wav")), &norm(sb), 48_000)?;
    }
    fs::create_dir_all("docs")?;
    if only.is_none() {
        fs::write("docs/coupled_results.csv", csv)?;
    }
    Ok(())
}
