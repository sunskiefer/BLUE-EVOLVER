//! CB-SPMP v2.2 Unified Oscillator, Self-TZFM, 2-Op Cross-TZFM, Hard-Sync & 4-Voice SoA SIMD Engine.
//! Tuned & verified: L=16, D=7 (fc=0.415, beta=12.2) + 127-tap (32-pair, beta=12.7) Halfband Decimator.
//! Passband (0..20 kHz @ 48 kHz): +-0.0015 dB | Stopband & Foldback Rejection: > 125.4 dB.

pub mod verify_targets;
pub mod exact;
pub mod simd;
pub mod bank;
pub mod lanes;

#[cfg(test)]
mod audit_tests;

use std::f64::consts::{PI, TAU};

#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Vec8(pub [f64; 8]);

#[repr(C, align(64))]
#[derive(Clone, Copy, Debug)]
pub struct Ring16(pub [f64; 16]);

impl Default for Ring16 {
    fn default() -> Self {
        Self([0.0; 16])
    }
}

#[repr(C, align(32))]
#[derive(Clone, Copy, Debug, Default)]
pub struct F64x4(pub [f64; 4]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TzSyncMode {
    Bidirectional,
    RisingEdgeOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaveformKind {
    Sine,
    Sawtooth,
    Triangle { symmetry_milli: u32 }, // e.g., 500 = 0.5
    PwmPam { duty_milli: u32 },
    Buchla259 { drive_milli: u32, bias_milli: i32 },
}

pub struct CbSpmpTables {
    pub a_transposed: [Ring16; 8],
    pub gl12_v: [f64; 12],
    pub gl12_proj: [Vec8; 12],
    pub bonnet_r0: [Vec8; 9],
    pub bonnet_r1: [Vec8; 10],
    pub bonnet_r2: [Vec8; 11],
    /// 127-tap linear-phase 2x -> 1x halfband decimator (32 symmetric odd taps; >125.4 dB stopband >= 28 kHz).
    pub hb_taps: [f64; 32],
}

impl Default for CbSpmpTables {
    fn default() -> Self {
        Self::new()
    }
}

impl CbSpmpTables {
    pub fn new() -> Self {
        const GL24_X: [f64; 12] = [
            0.06405689286260563, 0.1911188674736163, 0.3150426796961634, 0.4337935076260451,
            0.5454214713888396, 0.6480936519369755, 0.7401241915785544, 0.820001985973903,
            0.8864155270044011, 0.9382745520027328, 0.9747285559713095, 0.9951872199970213,
        ];
        const GL24_W: [f64; 12] = [
            0.12793819534675216, 0.1258374563468283, 0.12167047292780339, 0.1155056680537256,
            0.10744427011596563, 0.09761865210411388, 0.08619016153195328, 0.0733464814110803,
            0.05929858491543678, 0.04427743881741981, 0.02853138862893366, 0.0123412297999872,
        ];

        // v2.2 verified parameters: fc = 0.415, beta = 12.2 (-0.0028 dB @ 20k, -125.47 dB >= 76k)
        let fc = 0.415_f64;
        let beta = 12.2_f64;
        let i0_beta = bessel_i0(beta);
        let mut raw_a = [[0.0_f64; 8]; 16];

        for (m, row) in raw_a.iter_mut().enumerate() {
            let t_base = (m as f64) - 8.0;
            for k in 0..12 {
                for &sign in &[-1.0_f64, 1.0_f64] {
                    let xi = sign * GL24_X[k];
                    let w = 0.5 * GL24_W[k];
                    let u = 0.5 * (xi + 1.0);
                    let t = t_base + u;

                    let ratio = (t / 8.0).clamp(-1.0, 1.0);
                    let win = bessel_i0(beta * (1.0 - ratio * ratio).max(0.0).sqrt()) / i0_beta;
                    let arg = 2.0 * PI * fc * t;
                    let sinc = if arg.abs() < 1e-12 { 1.0 } else { arg.sin() / arg };
                    let h_val = 2.0 * fc * sinc * win;

                    let p = legendre_p8(xi);
                    for d in 0..8 {
                        row[d] += (2 * d + 1) as f64 * w * h_val * p[d];
                    }
                }
            }
        }

        let dc_sum: f64 = raw_a.iter().map(|r| r[0]).sum();
        let mut a_transposed = [Ring16::default(); 8];
        for d in 0..8 {
            for m in 0..16 {
                // Ring slot i is read out i ticks after it is written, so it must hold the
                // kernel for the tick that lies i ticks in the past: h at lag i + 1 − u,
                // which by the symmetry of h is the designed row 15 − i (not row i).
                a_transposed[d].0[15 - m] = raw_a[m][d] / dc_sum;
            }
        }

        const GL12_XI: [f64; 12] = [
            -0.9815606342467192, -0.9041172563704749, -0.7699026741943047,
            -0.5873179542866175, -0.3678314989981802, -0.1252334085114689,
             0.1252334085114689,  0.3678314989981802,  0.5873179542866175,
             0.7699026741943047,  0.9041172563704749,  0.9815606342467192,
        ];
        const GL12_WT: [f64; 12] = [
            0.04717533638651183, 0.10693932599531843, 0.16007832854334622,
            0.20316742672306592, 0.2334925365383548, 0.2491470458134028,
            0.2491470458134028, 0.2334925365383548, 0.20316742672306592,
            0.16007832854334622, 0.10693932599531843, 0.04717533638651183,
        ];
        let mut gl12_v = [0.0; 12];
        let mut gl12_proj = [Vec8::default(); 12];
        for q in 0..12 {
            gl12_v[q] = 0.5 * GL12_XI[q];
            let p = legendre_p8(GL12_XI[q]);
            let w = 0.5 * GL12_WT[q];
            for d in 0..8 {
                gl12_proj[q].0[d] = w * p[d];
            }
        }

        let bonnet_r0 = build_exact_bonnet_poly::<9>(0);
        let bonnet_r1 = build_exact_bonnet_poly::<10>(1);
        let bonnet_r2 = build_exact_bonnet_poly::<11>(2);

        // v2.2 127-tap (32 odd pairs) Halfband Kaiser Decimator (beta = 12.7, -125.46 dB >= 28 kHz)
        let hb_beta = 12.7_f64;
        let hb_i0 = bessel_i0(hb_beta);
        let mut hb_taps = [0.0; 32];
        let mut sum_odd = 0.0;
        for (k, tap) in hb_taps.iter_mut().enumerate() {
            let n = (2 * k + 1) as f64;
            let ratio = n / 64.0;
            let win = bessel_i0(hb_beta * (1.0 - ratio * ratio).sqrt()) / hb_i0;
            let sinc = (0.5 * PI * n).sin() / (PI * n);
            *tap = sinc * win;
            sum_odd += 2.0 * (*tap);
        }
        let scale = 0.5 / sum_odd;
        for tap in &mut hb_taps {
            *tap *= scale;
        }

        Self {
            a_transposed,
            gl12_v,
            gl12_proj,
            bonnet_r0,
            bonnet_r1,
            bonnet_r2,
            hb_taps,
        }
    }
}

fn build_exact_bonnet_poly<const N: usize>(r: usize) -> [Vec8; N] {
    let mut p_mono = [[0.0_f64; 11]; 8];
    p_mono[0][0] = 1.0;
    p_mono[1][1] = 1.0;
    for d in 2..8 {
        let df = d as f64;
        for k in 0..d {
            p_mono[d][k + 1] += ((2 * d - 1) as f64 / df) * p_mono[d - 1][k];
            p_mono[d][k] -= ((d - 1) as f64 / df) * p_mono[d - 2][k];
        }
    }
    let weight_mono = match r {
        0 => [0.5, 0.0, 0.0, 0.0],
        1 => [0.25, 0.25, 0.0, 0.0],
        2 => [0.125, 0.25, 0.125, 0.0],
        _ => unreachable!(),
    };
    let mut out = [Vec8::default(); N];
    for d in 0..8 {
        let mut prod = [0.0_f64; 11];
        for k in 0..=d {
            for j in 0..=r {
                prod[k + j] += p_mono[d][k] * weight_mono[j];
            }
        }
        let mut c0 = 0.0_f64;
        for m in 0..(N - 1) {
            let coeff = prod[m] / ((m + 1) as f64);
            out[m + 1].0[d] = coeff;
            let minus_one_pow = if (m + 1) % 2 == 0 { 1.0 } else { -1.0 };
            c0 -= coeff * minus_one_pow;
        }
        out[0].0[d] = c0;
    }
    out
}

#[inline(always)]
pub fn legendre_p8(x: f64) -> [f64; 8] {
    let p0 = 1.0;
    let p1 = x;
    let p2 = 1.5 * x * p1 - 0.5 * p0;
    let p3 = (5.0 * x * p2 - 2.0 * p1) / 3.0;
    let p4 = (7.0 * x * p3 - 3.0 * p2) / 4.0;
    let p5 = (9.0 * x * p4 - 4.0 * p3) / 5.0;
    let p6 = (11.0 * x * p5 - 5.0 * p4) / 6.0;
    let p7 = (13.0 * x * p6 - 6.0 * p5) / 7.0;
    [p0, p1, p2, p3, p4, p5, p6, p7]
}

pub fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0_f64;
    let mut term = 1.0_f64;
    let half_x2 = 0.25 * x * x;
    for k in 1..36 {
        term *= half_x2 / ((k * k) as f64);
        sum += term;
        if term < 1e-17 * sum {
            break;
        }
    }
    sum
}

#[inline(always)]
pub fn fast_sin_cycles(cycles: f64) -> f64 {
    let p = cycles - cycles.round();
    let q = if p.abs() > 0.25 {
        0.5_f64.copysign(p) - p
    } else {
        p
    };
    let x = TAU * q;
    let x2 = x * x;
    let poly = (-2.505210838544172e-8_f64)
        .mul_add(x2, 2.755731922398589e-6)
        .mul_add(x2, -1.984126984126984e-4)
        .mul_add(x2, 8.333333333333333e-3)
        .mul_add(x2, -1.6666666666666666e-1)
        .mul_add(x2, 1.0);
    x * poly
}

/// Threshold, slope and weight of the folder's cells.
pub(crate) const FOLDER_CELLS: [[f64; 3]; 5] =
    [[1.0, 2.6, -1.85], [2.15, 2.4, 1.75], [3.45, 2.3, -1.70], [4.85, 2.2, 1.65], [6.35, 2.1, -1.60]];

#[inline(always)]
pub fn buchla259_fold_scalar(x: f64) -> f64 {
    #[inline(always)]
    fn c2_cell_clip(u: f64) -> f64 {
        let uc = u.clamp(-3.0, 3.0);
        let u2 = uc * uc;
        uc * (27.0 + u2) / (27.0 + 9.0 * u2)
    }
    let mut acc = 0.45 * x;
    for [threshold, slope, weight] in FOLDER_CELLS {
        let pos = (x - threshold).max(0.0) * slope;
        let neg = (x + threshold).min(0.0) * slope;
        acc += weight * (c2_cell_clip(pos) + c2_cell_clip(neg));
    }
    c2_cell_clip(0.55 * acc)
}

#[inline(always)]
pub fn accumulate_and_shift_ring(
    ring: &mut Ring16,
    a_t: &[Ring16; 8],
    mu: &Vec8,
    active_moments: usize,
) -> f64 {
    #[cfg(target_arch = "aarch64")]
    unsafe {
        use std::arch::aarch64::*;
        let rp = ring.0.as_mut_ptr();
        let mut v0 = vld1q_f64(rp);
        let mut v1 = vld1q_f64(rp.add(2));
        let mut v2 = vld1q_f64(rp.add(4));
        let mut v3 = vld1q_f64(rp.add(6));
        let mut v4 = vld1q_f64(rp.add(8));
        let mut v5 = vld1q_f64(rp.add(10));
        let mut v6 = vld1q_f64(rp.add(12));
        let mut v7 = vld1q_f64(rp.add(14));

        for d in 0..active_moments {
            let m = vdupq_n_f64(*mu.0.get_unchecked(d));
            let ap = a_t.get_unchecked(d).0.as_ptr();
            v0 = vfmaq_f64(v0, vld1q_f64(ap), m);
            v1 = vfmaq_f64(v1, vld1q_f64(ap.add(2)), m);
            v2 = vfmaq_f64(v2, vld1q_f64(ap.add(4)), m);
            v3 = vfmaq_f64(v3, vld1q_f64(ap.add(6)), m);
            v4 = vfmaq_f64(v4, vld1q_f64(ap.add(8)), m);
            v5 = vfmaq_f64(v5, vld1q_f64(ap.add(10)), m);
            v6 = vfmaq_f64(v6, vld1q_f64(ap.add(12)), m);
            v7 = vfmaq_f64(v7, vld1q_f64(ap.add(14)), m);
        }

        let out = vgetq_lane_f64::<0>(v0);
        let zero = vdupq_n_f64(0.0);
        vst1q_f64(rp, vextq_f64::<1>(v0, v1));
        vst1q_f64(rp.add(2), vextq_f64::<1>(v1, v2));
        vst1q_f64(rp.add(4), vextq_f64::<1>(v2, v3));
        vst1q_f64(rp.add(6), vextq_f64::<1>(v3, v4));
        vst1q_f64(rp.add(8), vextq_f64::<1>(v4, v5));
        vst1q_f64(rp.add(10), vextq_f64::<1>(v5, v6));
        vst1q_f64(rp.add(12), vextq_f64::<1>(v6, v7));
        vst1q_f64(rp.add(14), vextq_f64::<1>(v7, zero));
        return out;
    }

    #[allow(unreachable_code)]
    {
        for d in 0..active_moments {
            let m = mu.0[d];
            let row = &a_t[d].0;
            for i in 0..16 {
                ring.0[i] = row[i].mul_add(m, ring.0[i]);
            }
        }
        let out = ring.0[0];
        ring.0.copy_within(1..16, 0);
        ring.0[15] = 0.0;
        out
    }
}

#[inline(always)]
fn eval_bonnet_vec8<const N: usize>(poly: &[Vec8; N], u: f64) -> Vec8 {
    let x = 2.0_f64.mul_add(u, -1.0);
    let mut acc = poly[N - 1];
    for k in (0..(N - 1)).rev() {
        let ck = &poly[k].0;
        for d in 0..8 {
            acc.0[d] = acc.0[d].mul_add(x, ck[d]);
        }
    }
    acc
}

#[derive(Clone, Copy, Debug, Default)]
pub struct C2PhaseState {
    pub phi_end: f64,
    pub w_m2: f64,
    pub w_m1: f64,
    pub w_0: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct IntraSamplePhase {
    pub phi_mid: f64,
    pub w_mid: f64,
    pub a1: f64,
    pub a2: f64,
    pub a3: f64,
    pub phi_start: f64,
    pub phi_end: f64,
    pub q_w0: f64,
    pub q_alpha: f64,
}

impl C2PhaseState {
    pub fn seed(&mut self, initial_phase: f64, initial_freq_per_2x: f64) {
        self.phi_end = initial_phase.rem_euclid(1.0);
        self.w_m2 = initial_freq_per_2x;
        self.w_m1 = initial_freq_per_2x;
        self.w_0 = initial_freq_per_2x;
    }

    #[inline(always)]
    pub fn step(&mut self, w_next: f64) -> IntraSamplePhase {
        let (wm2, wm1, w0, wp1) = (self.w_m2, self.w_m1, self.w_0, w_next);
        let w_mid = (9.0 * (wm1 + w0) - (wm2 + wp1)) * (1.0 / 16.0);
        let a1 = (27.0 * (w0 - wm1) - (wp1 - wm2)) * (1.0 / 24.0);
        let a2 = ((wp1 + wm2) - (w0 + wm1)) * 0.5;
        let a3 = (wp1 - wm2) - 3.0 * (w0 - wm1);

        let dphi = w_mid + a2 * (1.0 / 24.0);
        let phi_start = self.phi_end;
        // Exact: φ(0) − φ(−½) = ∫_{−½}^{0} ω(v) dv = Δφ/2 − α1/8 − α3/384.
        let phi_mid = phi_start + 0.5 * dphi - a1 * (1.0 / 8.0) - a3 * (1.0 / 384.0);
        let phi_end = phi_start + dphi;

        self.phi_end = phi_end - phi_end.floor();
        self.w_m2 = wm1;
        self.w_m1 = w0;
        self.w_0 = wp1;

        let q_w0 = -3.0 * phi_start + 4.0 * phi_mid - phi_end;
        // φ_q(u) = φ_start + q_w0·u + ½·q_alpha·u² through (0, φ_start), (½, φ_mid), (1, φ_end):
        // the u² coefficient is 2φ_s − 4φ_m + 2φ_e, so q_alpha is twice that.
        let q_alpha = 4.0 * phi_start - 8.0 * phi_mid + 4.0 * phi_end;

        IntraSamplePhase {
            phi_mid,
            w_mid,
            a1,
            a2,
            a3,
            phi_start,
            phi_end,
            q_w0,
            q_alpha,
        }
    }
}

pub struct CbSpmpOscillator {
    pub phase: C2PhaseState,
    /// Inertial momentum state `p` for Lorentz-bounded single-operator Self-TZFM
    pub self_tz_momentum: f64,
    ring: Ring16,
    /// 127-tap halfband decimator state (center tap at delay 63 -> index 31 of even branch)
    hb_even_delay: [f64; 32],
    hb_odd_hist: [f64; 64],
    hb_idx: usize,
}

impl Default for CbSpmpOscillator {
    fn default() -> Self {
        Self {
            phase: C2PhaseState::default(),
            self_tz_momentum: 0.0,
            ring: Ring16::default(),
            hb_even_delay: [0.0; 32],
            hb_odd_hist: [0.0; 64],
            hb_idx: 0,
        }
    }
}

impl CbSpmpOscillator {
    /// Total group delay of CB-SPMP v2.2 in base-rate (1x) samples:
    /// Continuous L=16 ring center = 8 ticks (2x) + 127-tap halfband center = 63 ticks (2x)
    /// + 1.5 ticks C2 stencil lookahead => 36.25 base samples (exact integer/half alignment in shootout).
    pub const GROUP_DELAY_2X_TICKS: usize = 8 + 63;

    #[inline(always)]
    pub fn decimate_2x_to_1x(&mut self, tables: &CbSpmpTables, s_even: f64, s_odd: f64) -> f64 {
        // The even sample written 31 calls ago (2x offset −62 from the newest even sample) sits
        // at index 30 before this call's shift; it is the centre of the odd pairs below.
        let center = 0.5 * self.hb_even_delay[30];
        self.hb_even_delay.copy_within(0..31, 1);
        self.hb_even_delay[0] = s_even;

        let idx = self.hb_idx & 63;
        self.hb_odd_hist[idx] = s_odd;

        let mut odd_acc = 0.0_f64;
        for k in 0..32 {
            let (i_front, i_back) = verify_targets::hb64_circular_pair_indices(idx, k);
            // Pair k holds the odd samples at offsets ±(63 − 2k) from the centre tap,
            // whose coefficient is hb_taps[31 − k] (hb_taps[j] is designed for offset 2j + 1).
            odd_acc = tables.hb_taps[31 - k].mul_add(
                self.hb_odd_hist[i_front] + self.hb_odd_hist[i_back],
                odd_acc,
            );
        }
        self.hb_idx = (idx + 1) & 63;
        center + odd_acc
    }

    /// Pushes one tick's Legendre moments (e.g. from [`exact::project_tick`]) through the
    /// projection ring and returns the ring's 2x output sample.
    #[inline(always)]
    pub fn push_moments(&mut self, tables: &CbSpmpTables, mu: &Vec8) -> f64 {
        accumulate_and_shift_ring(&mut self.ring, &tables.a_transposed, mu, 8)
    }

    /// Lorentz-Bounded Strang-Split Inertial Self-TZFM step:
    /// Computes next signed frequency `w_next` (capable of reversing cleanly through 0 Hz without Nyquist chaos!).
    #[inline(always)]
    pub fn step_lorentz_self_tzfm_freq(
        &mut self,
        base_freq_per_2x: f64,
        beta_self_per_2x: f64,
        tau_damping_ticks: f64,
        omega_max_ceiling: f64, // e.g., 0.44 cycles per 2x-tick (~42.2 kHz @ 96 kHz)
    ) -> f64 {
        let gamma = (-0.5 / tau_damping_ticks.max(0.25)).exp();
        let phi_curr = self.phase.phi_end;
        let p_half = gamma * self.self_tz_momentum
            + (1.0 - gamma) * beta_self_per_2x * fast_sin_cycles(phi_curr);
        let vel_half = p_half / (1.0 + (p_half / omega_max_ceiling).powi(2)).sqrt();
        let phi_probe = phi_curr + (base_freq_per_2x + vel_half);
        let p_next = gamma * p_half
            + (1.0 - gamma) * beta_self_per_2x * fast_sin_cycles(phi_probe);
        self.self_tz_momentum = p_next;
        let vel_next = p_next / (1.0 + (p_next / omega_max_ceiling).powi(2)).sqrt();
        base_freq_per_2x + vel_next
    }

    #[inline(always)]
    pub fn tick_2x_sine_tzfm(&mut self, tables: &CbSpmpTables, freq_per_2x: f64) -> f64 {
        let p = self.phase.step(freq_per_2x);
        let max_rate = p.w_mid.abs() + 0.5 * p.a1.abs();
        let mut mu = Vec8::default();

        if max_rate <= 1.25 {
            for q in 0..12 {
                let v = tables.gl12_v[q];
                let phi = p.phi_mid
                    + v * (p.w_mid
                        + v * (0.5 * p.a1 + v * ((1.0 / 6.0) * p.a2 + v * ((1.0 / 24.0) * p.a3))));
                let s = fast_sin_cycles(phi);
                let w_row = &tables.gl12_proj[q].0;
                for d in 0..8 {
                    mu.0[d] = w_row[d].mul_add(s, mu.0[d]);
                }
            }
        } else {
            let n_sub = ((max_rate * 0.85).ceil() as usize).clamp(2, 24);
            let inv_n = 1.0 / (n_sub as f64);
            for sub in 0..n_sub {
                let u_base = (sub as f64) * inv_n;
                for q in 0..12 {
                    let u = u_base + (tables.gl12_v[q] + 0.5) * inv_n;
                    let v = u - 0.5;
                    let phi = p.phi_mid
                        + v * (p.w_mid
                            + v * (0.5 * p.a1
                                + v * ((1.0 / 6.0) * p.a2 + v * ((1.0 / 24.0) * p.a3))));
                    let s = fast_sin_cycles(phi);
                    let w = tables.gl12_proj[q].0[0] * inv_n;
                    let leg = legendre_p8(2.0 * u - 1.0);
                    for d in 0..8 {
                        mu.0[d] = (w * leg[d]).mul_add(s, mu.0[d]);
                    }
                }
            }
        }
        accumulate_and_shift_ring(&mut self.ring, &tables.a_transposed, &mu, 8)
    }

    #[inline(always)]
    pub fn tick_2x_buchla259_tzfm(
        &mut self,
        tables: &CbSpmpTables,
        freq_per_2x: f64,
        drive: f64,
        bias: f64,
    ) -> f64 {
        let g = drive.clamp(0.05, 16.0);
        let p = self.phase.step(freq_per_2x);
        let eff_bw = g.max(1.0) * (p.w_mid.abs() + 0.5 * p.a1.abs());
        let mut mu = Vec8::default();

        if eff_bw <= 1.15 {
            for q in 0..12 {
                let v = tables.gl12_v[q];
                let phi = p.phi_mid
                    + v * (p.w_mid
                        + v * (0.5 * p.a1 + v * ((1.0 / 6.0) * p.a2 + v * ((1.0 / 24.0) * p.a3))));
                let folded = buchla259_fold_scalar(g.mul_add(fast_sin_cycles(phi), bias));
                let w_row = &tables.gl12_proj[q].0;
                for d in 0..8 {
                    mu.0[d] = w_row[d].mul_add(folded, mu.0[d]);
                }
            }
        } else {
            let n_sub = ((eff_bw * 0.85).ceil() as usize).clamp(2, 32);
            let inv_n = 1.0 / (n_sub as f64);
            for sub in 0..n_sub {
                let u_base = (sub as f64) * inv_n;
                for q in 0..12 {
                    let u = u_base + (tables.gl12_v[q] + 0.5) * inv_n;
                    let v = u - 0.5;
                    let phi = p.phi_mid
                        + v * (p.w_mid
                            + v * (0.5 * p.a1
                                + v * ((1.0 / 6.0) * p.a2 + v * ((1.0 / 24.0) * p.a3))));
                    let folded = buchla259_fold_scalar(g.mul_add(fast_sin_cycles(phi), bias));
                    let w = tables.gl12_proj[q].0[0] * inv_n;
                    let leg = legendre_p8(2.0 * u - 1.0);
                    for d in 0..8 {
                        mu.0[d] = (w * leg[d]).mul_add(folded, mu.0[d]);
                    }
                }
            }
        }
        accumulate_and_shift_ring(&mut self.ring, &tables.a_transposed, &mu, 8)
    }

    #[inline(always)]
    pub fn tick_2x_saw_tzfm(
        &mut self,
        tables: &CbSpmpTables,
        freq_per_2x: f64,
        sync_events: &[(f64, f64)],
    ) -> (f64, IntraSamplePhase) {
        let p = self.phase.step(freq_per_2x);
        let apex_u = if p.q_alpha.abs() > 1e-14 {
            (-p.q_w0 / p.q_alpha).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let phi_apex = p.phi_start + apex_u * (p.q_w0 + 0.5 * p.q_alpha * apex_u);
        let (k_s, k_e, k_a) = (p.phi_start.floor(), p.phi_end.floor(), phi_apex.floor());

        if sync_events.is_empty() && k_s == k_e && k_s == k_a {
            let b0 = 2.0 * (p.phi_mid - k_s) - 1.0;
            let b1 = p.w_mid;
            let b2 = 0.25 * p.a1;
            let b3 = (1.0 / 24.0) * p.a2;
            let b4 = (1.0 / 192.0) * p.a3;
            let mut mu = Vec8::default();
            mu.0[0] = b0 + (1.0 / 3.0) * b2 + 0.2 * b4;
            mu.0[1] = (1.0 / 3.0) * b1 + 0.2 * b3;
            mu.0[2] = (2.0 / 15.0) * b2 + (4.0 / 35.0) * b4;
            mu.0[3] = (2.0 / 35.0) * b3;
            mu.0[4] = (8.0 / 315.0) * b4;
            return (
                accumulate_and_shift_ring(&mut self.ring, &tables.a_transposed, &mu, 5),
                p,
            );
        }

        let mut mu = Vec8::default();
        let mut u_seg = 0.0_f64;
        let mut offset = 0.0_f64;
        for &(u_sync, phi_init) in sync_events {
            if u_sync > u_seg && u_sync < 1.0 {
                integrate_saw_interval(tables, &mut mu, p.phi_start + offset, p.q_w0, p.q_alpha, u_seg, u_sync);
                let raw = p.phi_start + u_sync * (p.q_w0 + 0.5 * p.q_alpha * u_sync);
                offset = phi_init - raw;
                u_seg = u_sync;
            }
        }
        integrate_saw_interval(tables, &mut mu, p.phi_start + offset, p.q_w0, p.q_alpha, u_seg, 1.0);
        if offset != 0.0 {
            self.phase.phi_end = (p.phi_end + offset).rem_euclid(1.0);
        }
        (
            accumulate_and_shift_ring(&mut self.ring, &tables.a_transposed, &mu, 8),
            p,
        )
    }

    #[inline(always)]
    pub fn tick_2x_triangle_tzfm(
        &mut self,
        tables: &CbSpmpTables,
        freq_per_2x: f64,
        symmetry: f64,
        sync_events: &[(f64, f64)],
    ) -> f64 {
        let sym = symmetry.clamp(0.02, 0.98);
        let p = self.phase.step(freq_per_2x);
        let mut mu = Vec8::default();
        let mut u_seg = 0.0_f64;
        let mut offset = 0.0_f64;

        for &(u_sync, phi_init) in sync_events {
            if u_sync > u_seg && u_sync < 1.0 {
                integrate_tri_interval(tables, &mut mu, p.phi_start + offset, p.q_w0, p.q_alpha, sym, u_seg, u_sync);
                let raw = p.phi_start + u_sync * (p.q_w0 + 0.5 * p.q_alpha * u_sync);
                offset = phi_init - raw;
                u_seg = u_sync;
            }
        }
        integrate_tri_interval(tables, &mut mu, p.phi_start + offset, p.q_w0, p.q_alpha, sym, u_seg, 1.0);
        if offset != 0.0 {
            self.phase.phi_end = (p.phi_end + offset).rem_euclid(1.0);
        }
        accumulate_and_shift_ring(&mut self.ring, &tables.a_transposed, &mu, 8)
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    pub fn tick_2x_pwm_pam_tzfm(
        &mut self,
        tables: &CbSpmpTables,
        freq_per_2x: f64,
        duty_start: f64,
        duty_end: f64,
        pam_start: f64,
        pam_end: f64,
        dc_balanced: bool,
        sync_events: &[(f64, f64)],
    ) -> f64 {
        let d0 = duty_start.clamp(0.01, 0.99);
        let d1 = duty_end.clamp(0.01, 0.99);
        let d_slope = d1 - d0;
        let d_mid = 0.5 * (d0 + d1);
        let (lvl_hi, lvl_lo) = if dc_balanced {
            (2.0 * (1.0 - d_mid), -2.0 * d_mid)
        } else {
            (1.0, -1.0)
        };
        let p = self.phase.step(freq_per_2x);
        let mut mu = Vec8::default();
        let mut u_seg = 0.0_f64;
        let mut offset = 0.0_f64;

        for &(u_sync, phi_init) in sync_events {
            if u_sync > u_seg && u_sync < 1.0 {
                integrate_pwm_pam_interval(
                    tables, &mut mu, p.phi_start + offset, p.q_w0, p.q_alpha,
                    d0, d_slope, pam_start, pam_end - pam_start, lvl_hi, lvl_lo, u_seg, u_sync,
                );
                let raw = p.phi_start + u_sync * (p.q_w0 + 0.5 * p.q_alpha * u_sync);
                offset = phi_init - raw;
                u_seg = u_sync;
            }
        }
        integrate_pwm_pam_interval(
            tables, &mut mu, p.phi_start + offset, p.q_w0, p.q_alpha,
            d0, d_slope, pam_start, pam_end - pam_start, lvl_hi, lvl_lo, u_seg, 1.0,
        );
        if offset != 0.0 {
            self.phase.phi_end = (p.phi_end + offset).rem_euclid(1.0);
        }
        accumulate_and_shift_ring(&mut self.ring, &tables.a_transposed, &mu, 8)
    }
}

/// Symplectic Störmer–Verlet 2-Operator Cross-Coupled Thru-Zero FM Pair (Op A <-> Op B).
#[derive(Default)]
pub struct SymplecticCrossTzfmPair {
    pub osc_a: CbSpmpOscillator,
    pub osc_b: CbSpmpOscillator,
}


impl SymplecticCrossTzfmPair {
    /// Steps ONE 2x-rate tick of mutually cross-modulating Thru-Zero FM operators (zero Newton solver,
    /// area-preserving Störmer–Verlet phase coupling) and returns `(out_a_2x, out_b_2x)`.
    #[inline(always)]
    pub fn tick_2x_cross_sine_saw(
        &mut self,
        tables: &CbSpmpTables,
        w_a0: f64,
        w_b0: f64,
        beta_b_to_a: f64,
        beta_a_to_b: f64,
        hard_sync_a_to_b: Option<TzSyncMode>,
    ) -> (f64, f64) {
        let phi_a_n = self.osc_a.phase.phi_end;
        let phi_b_n = self.osc_b.phase.phi_end;

        // 1. Half-step Op A phase using Op B's analytic state
        let w_a_half = w_a0 + beta_b_to_a * fast_sin_cycles(phi_b_n);
        let phi_a_half = phi_a_n + 0.5 * w_a_half;

        // 2. Full-step Op B instantaneous frequency evaluated at Op A's symplectic midpoint
        let w_b_next = w_b0 + beta_a_to_b * fast_sin_cycles(phi_a_half);
        let phi_b_pred = phi_b_n + w_b_next;

        // 3. Full-step Op A instantaneous frequency evaluated at Op B's updated phase
        let w_a_next = w_a0 + beta_b_to_a * fast_sin_cycles(phi_b_pred);

        let (out_a, traj_a) = self.osc_a.tick_2x_saw_tzfm(tables, w_a_next, &[]);
        let mut sync_buf = [(0.0, 0.0); 4];
        let n_sync = if let Some(mode) = hard_sync_a_to_b {
            extract_tz_sync_events(&traj_a, 0.0, mode, &mut sync_buf)
        } else {
            0
        };
        let (out_b, _) = self.osc_b.tick_2x_saw_tzfm(tables, w_b_next, &sync_buf[..n_sync]);
        (out_a, out_b)
    }
}

#[inline(always)]
fn solve_citardauq(phi0: f64, w0: f64, alpha: f64, target: f64, u_min: f64, u_max: f64, inc: bool) -> f64 {
    let delta = target - phi0;
    let disc = (w0 * w0 + 2.0 * alpha * delta).max(0.0).sqrt();
    let sign = if inc { 1.0 } else { -1.0 };
    let u = if w0 * sign >= 0.0 {
        let denom = w0 + sign * disc;
        if denom.abs() > 1e-18 { (2.0 * delta) / denom } else { 0.5 * (u_min + u_max) }
    } else if alpha.abs() > 1e-18 {
        (-w0 + sign * disc) / alpha
    } else {
        0.5 * (u_min + u_max)
    };
    u.clamp(u_min, u_max)
}

fn integrate_saw_interval(tables: &CbSpmpTables, mu: &mut Vec8, phi0: f64, w0: f64, alpha: f64, ua: f64, ub: f64) {
    if ub - ua <= 1e-15 { return; }
    if alpha.abs() > 1e-14 {
        let us = -w0 / alpha;
        if us > ua + 1e-13 && us < ub - 1e-13 {
            integrate_saw_arc(tables, mu, phi0, w0, alpha, ua, us);
            integrate_saw_arc(tables, mu, phi0, w0, alpha, us, ub);
            return;
        }
    }
    integrate_saw_arc(tables, mu, phi0, w0, alpha, ua, ub);
}

fn integrate_saw_arc(tables: &CbSpmpTables, mu: &mut Vec8, phi0: f64, w0: f64, alpha: f64, ua: f64, ub: f64) {
    let phi_a = phi0 + ua * (w0 + 0.5 * alpha * ua);
    let phi_b = phi0 + ub * (w0 + 0.5 * alpha * ub);
    let inc = phi_b >= phi_a;
    let mut k = if inc { phi_a.floor() as i64 } else { (phi_a.ceil() as i64) - 1 };
    let k_end = if inc { phi_b.floor() as i64 } else { (phi_b.ceil() as i64) - 1 };
    let step = if inc { 1 } else { -1 };

    let mut uc = ua;
    let mut b0c = eval_bonnet_vec8(&tables.bonnet_r0, uc);
    let mut b1c = eval_bonnet_vec8(&tables.bonnet_r1, uc);
    let mut b2c = eval_bonnet_vec8(&tables.bonnet_r2, uc);

    while k != k_end {
        let target = if inc { (k + 1) as f64 } else { k as f64 };
        let un = solve_citardauq(phi0, w0, alpha, target, uc, ub, inc);
        let (b0n, b1n, b2n) = (
            eval_bonnet_vec8(&tables.bonnet_r0, un),
            eval_bonnet_vec8(&tables.bonnet_r1, un),
            eval_bonnet_vec8(&tables.bonnet_r2, un),
        );
        let (c0, c1, c2) = (2.0 * (phi0 - k as f64) - 1.0, 2.0 * w0, alpha);
        for d in 0..8 {
            mu.0[d] += c0 * (b0n.0[d] - b0c.0[d]) + c1 * (b1n.0[d] - b1c.0[d]) + c2 * (b2n.0[d] - b2c.0[d]);
        }
        uc = un; b0c = b0n; b1c = b1n; b2c = b2n;
        k += step;
    }
    let (b0e, b1e, b2e) = (
        eval_bonnet_vec8(&tables.bonnet_r0, ub),
        eval_bonnet_vec8(&tables.bonnet_r1, ub),
        eval_bonnet_vec8(&tables.bonnet_r2, ub),
    );
    let (c0, c1, c2) = (2.0 * (phi0 - k_end as f64) - 1.0, 2.0 * w0, alpha);
    for d in 0..8 {
        mu.0[d] += c0 * (b0e.0[d] - b0c.0[d]) + c1 * (b1e.0[d] - b1c.0[d]) + c2 * (b2e.0[d] - b2c.0[d]);
    }
}

#[allow(clippy::too_many_arguments)]
fn integrate_tri_interval(tables: &CbSpmpTables, mu: &mut Vec8, phi0: f64, w0: f64, alpha: f64, sym: f64, ua: f64, ub: f64) {
    if ub - ua <= 1e-15 { return; }
    if alpha.abs() > 1e-14 {
        let us = -w0 / alpha;
        if us > ua + 1e-13 && us < ub - 1e-13 {
            integrate_tri_arc(tables, mu, phi0, w0, alpha, sym, ua, us);
            integrate_tri_arc(tables, mu, phi0, w0, alpha, sym, us, ub);
            return;
        }
    }
    integrate_tri_arc(tables, mu, phi0, w0, alpha, sym, ua, ub);
}

#[allow(clippy::too_many_arguments)]
fn integrate_tri_arc(tables: &CbSpmpTables, mu: &mut Vec8, phi0: f64, w0: f64, alpha: f64, sym: f64, ua: f64, ub: f64) {
    let phi_a = phi0 + ua * (w0 + 0.5 * alpha * ua);
    let phi_b = phi0 + ub * (w0 + 0.5 * alpha * ub);
    let inc = phi_b >= phi_a;
    let branch_of = |phi: f64, is_inc: bool| -> i64 {
        let adj = if is_inc { phi + 1e-15 } else { phi - 1e-15 };
        let k = adj.floor();
        2 * (k as i64) + if (adj - k) >= sym { 1 } else { 0 }
    };
    let mut idx = branch_of(phi_a, inc);
    let mut end_idx = branch_of(phi_b, !inc);
    // The arc is monotonic, so the end branch can never lie behind the start branch. The
    // ±1e-15 nudges above can disagree when both ends sit on the same corner (e.g. a
    // thru-zero apex exactly at a corner); without this clamp the loop below never ends.
    if (inc && end_idx < idx) || (!inc && end_idx > idx) {
        end_idx = idx;
    }
    let step = if inc { 1_i64 } else { -1_i64 };

    let mut uc = ua;
    let mut b0c = eval_bonnet_vec8(&tables.bonnet_r0, uc);
    let mut b1c = eval_bonnet_vec8(&tables.bonnet_r1, uc);
    let mut b2c = eval_bonnet_vec8(&tables.bonnet_r2, uc);
    let (inv_s, inv_1ms) = (1.0 / sym, 1.0 / (1.0 - sym));

    let mut accum = |br: i64, a0: &Vec8, a1: &Vec8, a2: &Vec8, e0: &Vec8, e1: &Vec8, e2: &Vec8| {
        let k = br.div_euclid(2) as f64;
        let (c0, c1, c2) = if br.rem_euclid(2) == 0 {
            (2.0 * (phi0 - k) * inv_s - 1.0, 2.0 * w0 * inv_s, alpha * inv_s)
        } else {
            ((1.0 + sym - 2.0 * (phi0 - k)) * inv_1ms, -2.0 * w0 * inv_1ms, -alpha * inv_1ms)
        };
        for d in 0..8 {
            mu.0[d] += c0 * (e0.0[d] - a0.0[d]) + c1 * (e1.0[d] - a1.0[d]) + c2 * (e2.0[d] - a2.0[d]);
        }
    };

    while idx != end_idx {
        let bnd = if inc { idx + 1 } else { idx };
        let kb = bnd.div_euclid(2) as f64;
        let target = if bnd.rem_euclid(2) == 0 { kb } else { kb + sym };
        let un = solve_citardauq(phi0, w0, alpha, target, uc, ub, inc);
        let (b0n, b1n, b2n) = (
            eval_bonnet_vec8(&tables.bonnet_r0, un),
            eval_bonnet_vec8(&tables.bonnet_r1, un),
            eval_bonnet_vec8(&tables.bonnet_r2, un),
        );
        accum(idx, &b0c, &b1c, &b2c, &b0n, &b1n, &b2n);
        uc = un; b0c = b0n; b1c = b1n; b2c = b2n;
        idx += step;
    }
    let (b0e, b1e, b2e) = (
        eval_bonnet_vec8(&tables.bonnet_r0, ub),
        eval_bonnet_vec8(&tables.bonnet_r1, ub),
        eval_bonnet_vec8(&tables.bonnet_r2, ub),
    );
    accum(end_idx, &b0c, &b1c, &b2c, &b0e, &b1e, &b2e);
}

#[allow(clippy::too_many_arguments)]
fn integrate_pwm_pam_interval(
    tables: &CbSpmpTables, mu: &mut Vec8, phi0: f64, w0: f64, alpha: f64,
    d0: f64, d_slope: f64, a0: f64, a_slope: f64, lvl_hi: f64, lvl_lo: f64, ua: f64, ub: f64,
) {
    if ub - ua <= 1e-15 { return; }
    let mut splits = [ua, ub, ub, ub];
    let mut n = 2;
    if alpha.abs() > 1e-14 {
        let u1 = -w0 / alpha;
        if u1 > ua + 1e-13 && u1 < ub - 1e-13 {
            splits[n - 1] = u1; splits[n] = ub; n += 1;
        }
        let u2 = -(w0 - d_slope) / alpha;
        if u2 > ua + 1e-13 && u2 < ub - 1e-13 && (u2 - u1).abs() > 1e-13 {
            splits[n - 1] = u2; splits[n] = ub; n += 1;
        }
        if n == 4 && splits[1] > splits[2] { splits.swap(1, 2); }
    }
    for s in 0..(n - 1) {
        let (sa, sb) = (splits[s], splits[s + 1]);
        if sb - sa <= 1e-15 { continue; }
        let mut uc = sa;
        let mut b0c = eval_bonnet_vec8(&tables.bonnet_r0, uc);
        let mut b1c = eval_bonnet_vec8(&tables.bonnet_r1, uc);
        for _ in 0..32 {
            let up = (uc + 1e-12).min(0.5 * (uc + sb));
            let phip = phi0 + up * (w0 + 0.5 * alpha * up);
            let dp = d0 + d_slope * up;
            let k = phip.floor();
            let lvl = if (phip - k) < dp { lvl_hi } else { lvl_lo };
            let mut un = sb;

            let phi_end = phi0 + sb * (w0 + 0.5 * alpha * sb);
            let inc_p = phi_end >= phip;
            let t_int = if inc_p { k + 1.0 } else { k };
            if (inc_p && phi_end >= t_int) || (!inc_p && phi_end <= t_int) {
                let r1 = solve_citardauq(phi0, w0, alpha, t_int, uc, sb, inc_p);
                if r1 > uc + 1e-14 && r1 < un { un = r1; }
            }
            let (psi0, w_psi) = (phi0 - d0, w0 - d_slope);
            let (psip, psi_end) = (phip - dp, phi_end - (d0 + d_slope * sb));
            let inc_d = psi_end >= psip;
            if (inc_d && psip <= k && psi_end >= k) || (!inc_d && psip >= k && psi_end <= k) {
                let r2 = solve_citardauq(psi0, w_psi, alpha, k, uc, sb, inc_d);
                if r2 > uc + 1e-14 && r2 < un { un = r2; }
            }

            let b0n = eval_bonnet_vec8(&tables.bonnet_r0, un);
            let b1n = eval_bonnet_vec8(&tables.bonnet_r1, un);
            let (c0, c1) = (lvl * a0, lvl * a_slope);
            for d in 0..8 {
                mu.0[d] += c0 * (b0n.0[d] - b0c.0[d]) + c1 * (b1n.0[d] - b1c.0[d]);
            }
            if un >= sb - 1e-14 { break; }
            uc = un; b0c = b0n; b1c = b1n;
        }
    }
}

pub fn extract_tz_sync_events(
    leader: &IntraSamplePhase,
    phi_init: f64,
    mode: TzSyncMode,
    out_events: &mut [(f64, f64); 4],
) -> usize {
    let mut count = 0;
    let mut check_arc = |ua: f64, ub: f64| {
        if ub - ua <= 1e-14 { return; }
        let pa = leader.phi_start + ua * (leader.q_w0 + 0.5 * leader.q_alpha * ua);
        let pb = leader.phi_start + ub * (leader.q_w0 + 0.5 * leader.q_alpha * ub);
        let inc = pb >= pa;
        if mode == TzSyncMode::RisingEdgeOnly && !inc { return; }
        let mut k = if inc { pa.floor() as i64 } else { (pa.ceil() as i64) - 1 };
        let ke = if inc { pb.floor() as i64 } else { (pb.ceil() as i64) - 1 };
        let step = if inc { 1 } else { -1 };
        while k != ke && count < 4 {
            let target = if inc { (k + 1) as f64 } else { k as f64 };
            let us = solve_citardauq(leader.phi_start, leader.q_w0, leader.q_alpha, target, ua, ub, inc);
            if us > 0.0 && us < 1.0 {
                out_events[count] = (us, phi_init);
                count += 1;
            }
            k += step;
        }
    };
    if leader.q_alpha.abs() > 1e-14 {
        let us = -leader.q_w0 / leader.q_alpha;
        if us > 1e-13 && us < 1.0 - 1e-13 {
            check_arc(0.0, us);
            check_arc(us, 1.0);
            return count;
        }
    }
    check_arc(0.0, 1.0);
    count
}
