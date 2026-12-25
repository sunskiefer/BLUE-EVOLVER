//! Renders the shootout cases on the Bluebox analog voice (`zerosize-audio/bluebox`,
//! crate `bluebox-analog`, driven the way its own `bluebox-oscbench` drives it) when the
//! `bluebox-compare` feature is on.
//!
//! Bluebox's analog oscillator is a Curtis-style ramp core with a thru-zero FM add-on
//! (`f = f₀(1 + 4·depth·m)`); its waveshaper gives saw, triangle (fixed 50 % symmetry) and
//! pulse. It has no sine core, no wavefolder, and its self/cross-FM laws differ from
//! CB-SPMP's, so cases 2, 3, 4 and 8 return `None`. Cases 14–17 are
//! built as one TZFM voice (`f₀(t) + dev(t)·m(t)`, a ±1 pulse, a 50 % triangle, a saw), so
//! Bluebox renders exactly their law. Settings: nominal tolerances, no noise,
//! no self-heating, `Precision::Reference`, the **ideal** TZFM core, internal rate 2 × 48 kHz,
//! output = the voice's `mix` probe decimated by `bluebox-oscbench`'s 140 dB half-band.

/// `(48 kHz samples, note on what differs from the CB-SPMP case)`.
pub type Rendered = (Vec<f64>, &'static str);

#[cfg(not(feature = "bluebox-compare"))]
pub fn try_render_bluebox_case(_case_idx: usize, _n_samples: usize) -> Option<Rendered> {
    None
}

#[cfg(feature = "bluebox-compare")]
pub fn try_render_bluebox_case(case_idx: usize, n_samples: usize) -> Option<Rendered> {
    imp::render(case_idx, n_samples)
}

#[cfg(feature = "bluebox-compare")]
mod imp {
    use super::Rendered;
    use bluebox_analog::comparator::LogicEdge;
    use bluebox_analog::signal::{CvInputs, Signal, VoiceInputs};
    use bluebox_analog::tzfm::{Modulator, TzfmInputs};
    use bluebox_analog::voice::{Probes, VoiceOutput};
    use bluebox_oscbench::bluebox::{voice, DEPTH_LAW};
    use bluebox_oscbench::decimate::Cascade;
    use std::f64::consts::TAU;

    const FS48: f64 = 48_000.0;
    const OS: usize = 2;

    #[derive(Clone, Copy, PartialEq)]
    enum Wave {
        Saw,
        Tri,
        Pulse,
    }

    /// Per-sample drive of the voice at `OS × 48 kHz`.
    struct Drive {
        wave: Wave,
        /// f₀ per sample, Hz.
        f0: Vec<f64>,
        depth: Vec<f64>,
        /// Modulator value at each sample's end.
        m: Vec<f64>,
        /// Pulse width (fraction) at each sample's midpoint.
        width: Vec<f64>,
        /// Hard-sync instants, s.
        sync: Vec<f64>,
    }

    pub fn render(case_idx: usize, n48: usize) -> Option<Rendered> {
        let n = n48 * OS;
        let fs = FS48 * OS as f64;
        let h = 1.0 / fs;
        let dur = n48 as f64 / FS48;
        let prog = |t: f64| (t / dur).clamp(0.0, 1.0);
        let t_end = |k: usize| (k + 1) as f64 * h;
        let t_mid = |k: usize| (k as f64 + 0.5) * h;

        let (drive, note) = match case_idx {
            0 => {
                let f0 = 911.3;
                (
                    Drive {
                        wave: Wave::Saw,
                        f0: vec![f0; n],
                        depth: (0..n).map(|k| (2000.0 + 16_000.0 * prog(t_end(k))) / (DEPTH_LAW * f0)).collect(),
                        m: (0..n).map(|k| (TAU * 2741.9 * t_end(k)).sin()).collect(),
                        width: vec![0.5; n],
                        sync: vec![],
                    },
                    "same FM law",
                )
            }
            4 => (
                Drive {
                    wave: Wave::Saw,
                    f0: (0..n).map(|k| 2197.4 + 6600.0 * prog(t_mid(k))).collect(),
                    depth: vec![1e-9; n], // engage the add-on (its sync input) with no FM
                    m: vec![0.0; n],
                    width: vec![0.5; n],
                    sync: sync_times(&|t| super::super::lead_of(4, t), n, h),
                },
                "same sync law",
            ),
            // the complex-modulation cases: the same law f₀(t) + dev(t)·m(t) through the
            // voice's TZFM add-on, f = f₀(1 + DEPTH_LAW·depth·m)
            13..=16 => {
                let parts = |t: f64| super::super::complex_parts(case_idx, t, dur);
                let f0: Vec<f64> = (0..n).map(|k| parts(t_mid(k)).0).collect();
                (
                    Drive {
                        wave: match case_idx {
                            14 => Wave::Tri,
                            15 => Wave::Pulse,
                            _ => Wave::Saw,
                        },
                        depth: (0..n).map(|k| parts(t_end(k)).1 / (DEPTH_LAW * f0[k])).collect(),
                        m: (0..n).map(|k| parts(t_end(k)).2).collect(),
                        width: (0..n).map(|k| parts(t_mid(k)).3).collect(),
                        sync: if case_idx == 16 { sync_times(&|t| super::super::lead_of(16, t), n, h) } else { vec![] },
                        f0,
                    },
                    "same modulation law",
                )
            }
            5 => {
                let f0 = 733.1;
                (
                    Drive {
                        wave: Wave::Tri,
                        f0: vec![f0; n],
                        depth: (0..n).map(|k| 9500.0 * prog(t_end(k)) / (DEPTH_LAW * f0)).collect(),
                        m: (0..n).map(|k| (TAU * 1913.7 * t_end(k)).sin()).collect(),
                        width: vec![0.5; n],
                        sync: vec![],
                    },
                    "Bluebox triangle is fixed at 50 % symmetry, so it differs once CB-SPMP morphs",
                )
            }
            6 => {
                let f0 = 541.7;
                (
                    Drive {
                        wave: Wave::Pulse,
                        f0: vec![f0; n],
                        depth: vec![7500.0 / (DEPTH_LAW * f0); n],
                        m: (0..n).map(|k| (TAU * 1619.3 * t_end(k)).sin()).collect(),
                        width: (0..n).map(|k| 0.50 + 0.42 * (TAU * 610.0 * t_mid(k)).sin()).collect(),
                        sync: vec![],
                    },
                    "PWM held per sample; DC balance and PAM applied after the voice",
                )
            }
            _ => return None,
        };

        let mix = run_voice(&drive, n, fs);
        let mut y = Cascade::new(OS).process(&mix);
        y.truncate(n48);
        if case_idx == 6 {
            // CB-SPMP case 7 is the DC-balanced pulse (levels 2(1-d), -2d) times the PAM
            // envelope: (p + 1 - 2d)·pam with p the ±1 pulse.
            for (i, v) in y.iter_mut().enumerate() {
                let t = i as f64 / FS48;
                let d = 0.50 + 0.42 * (TAU * 610.0 * t).sin();
                let pam = 0.35 + 0.65 * (0.5 + 0.5 * (TAU * 115.0 * t).cos());
                *v = (*v + 1.0 - 2.0 * d) * pam;
            }
        }
        Some((y, note))
    }

    /// Leader wraps (either direction): instants from a fine trapezoid integration of the
    /// leader's frequency, each linearly interpolated within its sub-step.
    fn sync_times(lead: &dyn Fn(f64) -> f64, n: usize, h: f64) -> Vec<f64> {
        let mut sync = Vec::new();
        let sub = 64;
        let dt = h / sub as f64;
        let mut phi = 0.0_f64;
        for j in 0..n * sub {
            let t = j as f64 * dt;
            let next = phi + 0.5 * (lead(t) + lead(t + dt)) * dt;
            if next.floor() != phi.floor() {
                let target = if next > phi { next.floor() } else { phi.floor() };
                sync.push(t + dt * (target - phi) / (next - phi));
            }
            phi = next;
        }
        sync
    }

    fn run_voice(d: &Drive, n: usize, fs: f64) -> Vec<f64> {
        let h = 1.0 / fs;
        let mut v = voice(OS, true);
        let p = v.components().converter_a;
        let span = if d.wave == Wave::Tri { 5.0 } else { 2.5 };
        let g = 1.0 / p.rt + 1.0 / p.rt_switched;
        let ws = |f0: f64| span * (p.ct + p.c_stray) * f0 / p.mirror_gain / g + p.vi_offset;
        // DSP timer reset pulses (2 µs) at the follower's own f₀, as the firmware would issue.
        let mut resets = Vec::new();
        let mut phase = 0.5;
        for k in 0..n {
            let next = phase + d.f0[k] * h;
            if next >= 1.0 {
                let t = k as f64 * h + h * (1.0 - phase) / (next - phase);
                resets.push(LogicEdge::new(t, true));
                resets.push(LogicEdge::new(t + 2e-6, false));
            }
            phase = next.fract();
        }
        let (wsel, pw_default) = match d.wave {
            Wave::Saw | Wave::Tri => (4.0, -1.0),
            Wave::Pulse => (2.0, 0.0),
        };
        let block = 256 * OS;
        let range_on = [LogicEdge::new(0.0, true)];
        let mut out = VoiceOutput::default();
        let mut pr = Probes::default();
        let mut mix = Vec::with_capacity(n);
        let (mut ri, mut si) = (0, 0);
        let mut ws_buf = vec![0.0; block];
        let mut pw_buf = vec![0.0; block];
        let mut k0 = 0;
        while k0 < n {
            let len = block.min(n - k0);
            let t1 = (k0 + len) as f64 * h;
            let r0 = ri;
            while ri < resets.len() && resets[ri].time < t1 {
                ri += 1;
            }
            let s0 = si;
            while si < d.sync.len() && d.sync[si] < t1 {
                si += 1;
            }
            for j in 0..len {
                ws_buf[j] = ws(d.f0[k0 + j]);
                pw_buf[j] = if d.wave == Wave::Pulse { d.width[k0 + j] * span } else { pw_default };
            }
            let inputs = VoiceInputs {
                cv: CvInputs {
                    wave_shape_a: Signal::Samples(&ws_buf[..len]),
                    pulse_width_a: Signal::Samples(&pw_buf[..len]),
                    wave_select: Signal::Const(wsel),
                    balance: Signal::Const(5.0),
                    frequency: Signal::Const(3.0),
                    gain: Signal::Const(4.0),
                    ..CvInputs::stock()
                },
                reset: &resets[r0..ri],
                range: if k0 == 0 { &range_on } else { &[] },
                ..VoiceInputs::default()
            };
            let tzi = TzfmInputs {
                depth: Signal::Samples(&d.depth[k0..k0 + len]),
                modulator: Modulator::Samples(Signal::Samples(&d.m[k0..k0 + len])),
                f0: Some(Signal::Samples(&d.f0[k0..k0 + len])),
                sync: &d.sync[s0..si],
            };
            v.process_tzfm(len, &inputs, &tzi, &mut out, Some(&mut pr));
            mix.extend_from_slice(&pr.mix);
            k0 += len;
        }
        mix
    }
}
