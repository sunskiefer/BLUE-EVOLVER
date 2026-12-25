//! Renders the CB-SPMP shootout: 17 cases (thru-zero FM, self- and cross-FM networks, hard
//! sync, PWM/PAM, a wavefolder, sequenced and enveloped modulation), each by
//!   1. CB-SPMP v3 (`exact.rs` + `simd.rs`) at 2x,
//!   2. the popular anti-aliased oscillators at 2x: polyBLEP, sinc-BLEP, first-order ADAA,
//!      and FunDSP's and Faust's own oscillators (`--features external-compare,faust-compare`),
//!   3. the reference: the oscillator at 4096x (box-filtered sub-ticks, Simpson / RK4 phase,
//!      −200 dB decimator; `TRUTH_OS` overrides the rate).
//!
//! CB-SPMP v3 also runs as a voice of a group of four (`bank.rs`; see `four.rs`). Every engine is
//! scored against the reference (fractionally aligned, 20 Hz - 19 kHz SNR) and timed. Writes 32-bit
//! float WAVs, `output_wavs/results.csv` and `output_wavs/SHOOTOUT_REPORT.md`.
//! `SHOOTOUT_DEPTH=d` scales every case's modulation depth by `d` (the complexity sweep).
//! `SHOOTOUT_CASES=1,9` renders a subset; `DUMP_F64=1` also dumps the v3 residual and the
//! truth as raw f64.

use cb_spmp_handover::exact::{self, OdeOsc, PhaseClock, PhasePoly, Shape, V3Filter, V3Stream, MOMENTS};
use cb_spmp_handover::*;
use std::f64::consts::{PI, TAU};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Instant;

const FS_BASE: f64 = 48_000.0;
const FS_2X: f64 = 96_000.0;

/// Sanity cases: a fixed-pitch saw and sine (1234.5 Hz = 2469/2 Hz exactly).
const STATIC_SAW_HZ: f64 = 1234.5;

/// Analysis band for every comparison, Hz.
const BAND_HZ: (f64, f64) = (20.0, 19_000.0);

struct Case {
    slug: &'static str,
    desc: &'static str,
}

const CASES: [Case; 17] = [
    Case { slug: "01_saw_extreme_tzfm", desc: "Saw TZFM, fc 911.3 Hz, fm 2741.9 Hz, deviation 2 -> 18 kHz" },
    Case { slug: "02_sine_ultrasonic_tzfm", desc: "Sine TZFM, fc 613.7 Hz, fm 3411.3 Hz, deviation 4 -> 42 kHz" },
    Case { slug: "03_self_tzfm_inertial", desc: "Lorentz-bounded inertial self-TZFM saw, 480 Hz, beta 0 -> 14x" },
    Case { slug: "04_cross_2op_symplectic_tzfm", desc: "2-op cross-TZFM saws, 523.25 <-> 783.99 Hz, index 0 -> 16 kHz" },
    Case { slug: "05_hardsync_bidirectional_tzfm", desc: "TZ leader 483.1 Hz +-2.4 kHz hard-syncs saw 2.2 -> 8.8 kHz (bidirectional)" },
    Case { slug: "06_triangle_varsym_tzfm", desc: "Triangle, symmetry 0.50 -> 0.08, TZFM fc 733.1 Hz, dev 0 -> 9.5 kHz" },
    Case { slug: "07_pwm_pam_tzfm", desc: "DC-balanced pulse, PWM at 610 Hz, PAM at 115 Hz, TZFM fc 541.7 Hz dev 7.5 kHz" },
    Case { slug: "08_buchla259_wavefolder_tzfm", desc: "Buchla-259-style folder, drive 1 -> 9.5, bias 0.18, TZFM sine fc 419.3 Hz" },
    Case { slug: "09_static_saw_sanity", desc: "Sanity check: fixed-pitch saw at 1234.5 Hz, no modulation" },
    Case { slug: "10_static_sine_sanity", desc: "Sanity check: fixed-pitch sine at 1234.5 Hz, no modulation" },
    Case { slug: "11_fm4_stack_sequenced_adsr", desc: "4-op TZFM stack D->C->B->A (ratios 1, 2, 3.51, 5.015), sine out; 8-step pitch sequence, per-step ADSR on all three indices (peak 18x/10x/6x note)" },
    Case { slug: "12_cross3_ring_sequenced_env", desc: "3-op cross-modulation ring A->B->C->A (220 / 331.7 / 497.3 Hz) coupled through phase differences, depths sequenced (4 steps) x decaying envelope, up to 1.2 kHz; the ring is pulled in and out of lock; out saw A + sine C" },
    Case { slug: "13_feedback_fm_env_swept", desc: "Inertial self-feedback FM, 6-step pitch sequence, feedback amount swept by a per-step ADSR (to 0.92x note); out sine + saw" },
    Case { slug: "14_saw_seq_fm_of_fm", desc: "Saw, 8-step gliding pitch sequence (87-220 Hz); TZFM by a modulator that is itself FM'd (331.7 Hz, index 2.2 at 97.3 Hz); per-step envelope on the depth (to 6.4 kHz) times a 0.7 Hz LFO" },
    Case { slug: "15_tri_polyrhythm_tzfm", desc: "Triangle (50 %), 392 Hz with 5.3 Hz vibrato; TZFM by three incommensurate modulators (523.1 / 787.9 / 1201.3 Hz), depth swept to 7 kHz under a 1.5 Hz tremolo" },
    Case { slug: "16_pulse_seq_pwm_tzfm", desc: "Pulse (+-1), 12-step gliding bass sequence; width sequenced 0.12-0.85 plus a 3.7 Hz LFO; TZFM by an amplitude-modulated 1873.1 Hz + 211 Hz modulator, depth enveloped per step (to 3.5 kHz)" },
    Case { slug: "17_sync_fm_leader_seq_follower", desc: "Hard sync: TZ leader 261.6 Hz +-1.8 kHz, itself FM'd (index 1.3 at 59.9 Hz), resets a saw follower on an 8-step gliding sequence (1.5-5.2 kHz) with vibrato and 2311.7 Hz FM" },
];

fn main() -> std::io::Result<()> {
    let out_dir = Path::new("output_wavs");
    fs::create_dir_all(out_dir)?;

    println!("[1/3] Building the v3 filter chain and the reference decimators...");
    let filt = V3Filter::new();
    // COUPLED=1: the coupled-mode voice scenes only (see coupled.rs)
    if std::env::var("COUPLED").is_ok() {
        return coupled::run(&filt, out_dir);
    }
    // BENCH_V3=case[,threads]: time v3 alone on one case (2 s of audio per voice), one voice
    // per thread, all threads at once; prints the real-time factor and voices per core.
    if let Ok(v) = std::env::var("BENCH_V3") {
        let mut it = v.split(',').map(|x| x.trim().parse::<usize>().unwrap());
        let idx = it.next().unwrap() - 1;
        let threads = it.next().unwrap_or(1);
        let n = 96_000;
        let t = Instant::now();
        let per: Vec<f64> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..threads)
                .map(|_| {
                    sc.spawn(|| {
                        let t = Instant::now();
                        std::hint::black_box(render_v3_case(idx, n, &filt));
                        let el = t.elapsed().as_secs_f64();
                        // per-block cost as a share of a 64-sample block's real time (1.333 ms)
                        let mut b = BLOCKS.with(|b| b.take());
                        let mut hist = [0usize; 13];
                        for &(_, l) in &b {
                            hist[l as usize] += 1;
                        }
                        b.sort_unstable_by(|x, y| x.0.total_cmp(&y.0));
                        let q = |p: f64| 100.0 * b[((b.len() - 1) as f64 * p) as usize].0 / (64.0 / FS_BASE);
                        let used: Vec<String> = hist.iter().enumerate().filter(|(_, c)| **c > 0).map(|(l, c)| format!("L{l}:{c}")).collect();
                        println!(
                            "  blocks: median {:.0}%, p99 {:.0}%, max {:.0}% of real time; levels {}",
                            q(0.5), q(0.99), q(1.0), used.join(" ")
                        );
                        el
                    })
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let wall = t.elapsed().as_secs_f64();
        let mean = per.iter().sum::<f64>() / per.len() as f64;
        println!(
            "case {}: {threads} voice(s) x 2.0 s of audio in {wall:.3} s wall; per voice {mean:.3} s CPU = {:.2}x real time",
            idx + 1, 2.0 / mean
        );
        return Ok(());
    }
    // The reference: the oscillator at 4096x (box-filtered sub-ticks, Simpson / RK4 phase, a
    // −200 dB Kaiser decimator). TRUTH_OS overrides the rate.
    let truth = Reference::new(std::env::var("TRUTH_OS").ok().and_then(|v| v.parse().ok()).unwrap_or(4096), true);
    // first-order ADAA at v3's rate: each 2x sample is the waveform's exact mean over the
    // sample (from its antiderivative), Simpson phase or RK4, the same −200 dB-class decimator
    let adaa2 = Reference::new(2, true);

    // 2.0 seconds per WAV (96,000 samples @ 48 kHz)
    let n_samples = 96_000_usize;
    let nfft = 1 << 17;
    let g_v3: Vec<f64> = (0..nfft / 2)
        .map(|k| {
            let f = k as f64 * FS_BASE / nfft as f64;
            if f <= BAND_HZ.1 + 100.0 { filt.gain(f / FS_2X) } else { 1.0 }
        })
        .collect();
    let flat = vec![1.0; nfft / 2];
    // the BLEP engines run at 2x and are decimated by v3's halfband: that is their only
    // linear filter, so it is their exact gain
    let g_hb: Vec<f64> = (0..nfft / 2)
        .map(|k| {
            let f = k as f64 * FS_BASE / nfft as f64;
            let (re, im) = filt.hb_response(f / FS_2X);
            if f <= BAND_HZ.1 + 100.0 { (re * re + im * im).sqrt() } else { 1.0 }
        })
        .collect();
    let (poly, sincb) = (blep::Blep::poly(), blep::Blep::sinc());

    // SHOOTOUT_CASES=1,9 renders a subset (1-based case numbers).
    let only: Option<Vec<usize>> = std::env::var("SHOOTOUT_CASES")
        .ok()
        .map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect());
    let selected: Vec<usize> = (0..CASES.len())
        .filter(|i| only.as_ref().is_none_or(|o| o.contains(&(i + 1))))
        .collect();

    println!("[2/3] Rendering {} cases (v3, the {}x reference, BLEP, ADAA, FunDSP, Faust) on all cores...", selected.len(), truth.os);
    struct Rendered {
        ex: Vec<f64>,
        truth: Vec<f64>,
        /// first-order ADAA at 2x, with its CPU time
        adaa: (Vec<f64>, f64),
        bb: Option<bluebox_adapter::Rendered>,
        /// polyBLEP and sinc-BLEP outputs with their CPU times, where the case has a BLEP form.
        bl: Option<[(Vec<f64>, f64); 2]>,
        /// FunDSP's engines, with `--features external-compare`.
        fd: Option<fundsp_adapter::Rendered>,
        /// Faust's engines, with `--features faust-compare`.
        fa: Option<faust_adapter::Rendered>,
        secs: f64,
        /// The same case by the four-voice engine, with the CPU time of one of the four voices.
        four: (Vec<f64>, f64),
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| loop {
                let j = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(&idx) = selected.get(j) else { break };
                let timed = |f: &dyn Fn() -> Vec<f64>| {
                    let t = Instant::now();
                    let y = f();
                    (y, t.elapsed().as_secs_f64())
                };
                let (ex, t_ex) = timed(&|| render_v3_case(idx, n_samples, &filt));
                let (four, t_four) = timed(&|| four::render_case(idx, n_samples, &filt));
                let adaa = timed(&|| render_reference_case(idx, n_samples, &adaa2));
                let r = Rendered {
                    ex,
                    truth: render_reference_case(idx, n_samples, &truth),
                    adaa,
                    bb: bluebox_adapter::try_render_bluebox_case(idx, n_samples),
                    bl: has_blep(idx).then(|| {
                        [&poly, &sincb].map(|b| {
                            let t = Instant::now();
                            let y = render_blep_case(idx, n_samples, b, &filt);
                            (y, t.elapsed().as_secs_f64())
                        })
                    }),
                    fd: {
                        let dur = n_samples as f64 / FS_BASE;
                        fundsp_adapter::render(
                            idx,
                            n_samples,
                            &|t| mod_freq_hz_at_time(idx, t, dur),
                            &|x| decimate_like_v3(x, &filt, n_samples),
                            FS_2X,
                        )
                    },
                    fa: {
                        let dur = n_samples as f64 / FS_BASE;
                        faust_adapter::render(
                            idx,
                            n_samples,
                            &|t| mod_freq_hz_at_time(idx, t, dur),
                            &|x| decimate_like_v3(x, &filt, n_samples),
                            FS_2X,
                        )
                    },
                    secs: t_ex,
                    four: (four, t_four / 4.0),
                };
                println!("  -> rendered case {}: {}", idx + 1, CASES[idx].slug);
                results.lock().unwrap().push((idx, r));
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|r| r.0);

    let mut report = format!(
        "# CB-SPMP shootout: v3 and the popular anti-aliased oscillators against a {os}x reference\n\n\
         **Reference** is the oscillator at {os}x with every sub-tick holding the waveform's exact mean \
         over the sub-tick, its phase advanced by Simpson's rule on the frequency law or RK4 on the \
         network's ODE (split at every sequencer and envelope breakpoint), decimated by a −200 dB Kaiser \
         FIR. **CB-SPMP v3** is the exact core at 2x (`src/exact.rs`, `src/simd.rs`). **polyBLEP 2x** and \
         **sinc-BLEP 2x** (2-sample polynomial and Kaiser-windowed-sinc residuals, with BLAMP) run at v3's \
         rate through v3's halfband, given the exact phase integral per sample. **ADAA 2x** is first-order \
         antiderivative anti-aliasing. **FunDSP** and **Faust** are those libraries' own oscillators, \
         best engine per case. Every engine is aligned to the reference by a fractional delay and has \
         its own filter gain divided out. Figures are SNR against the reference in 20 Hz - 19 kHz \
         (higher is better), over the central 1.66 s of each 2 s case. CPU is single-thread render time \
         of v3 for the 2 s case.\n\n\
         | Case | Description | **CB-SPMP v3 2x** | ADAA 2x | polyBLEP 2x | sinc-BLEP 2x | FunDSP 2x | Faust 2x | CPU v3 (s) |\n\
         | :--- | :--- | ---: | ---: | ---: | ---: | :--- | :--- | ---: |\n",
        os = truth.os
    );

    println!("[3/3] Measuring and writing WAVs...");
    let g_truth = truth.gain(nfft);
    let g_adaa = adaa2.gain(nfft);
    let mut csv = String::from("case,slug,v3,adaa2,polyblep2,sincblep2,fundsp_best,fundsp_engine,faust_best,faust_engine,bluebox,cpu_v3,cpu_adaa2,cpu_polyblep2,cpu_sincblep2,v3_four,v3_four_difference\n");
    for (idx, r) in &results {
        let case = &CASES[*idx];
        let slug = case.slug;
        let score = |c: &Comparison| c.snr_full_db;
        let box_out = box_output(*idx);
        let gt = if box_out { &g_truth.1 } else { &g_truth.0 };
        let ex = compare(&r.ex, &g_v3, &r.truth, gt, nfft, true);
        if std::env::var("DUMP_F64").is_ok() {
            eprintln!("ex: first {:.2} full {:.2} delay {:.6}", ex.snr_first_db, ex.snr_full_db, ex.delay);
            let bytes: Vec<u8> = ex.residual.iter().chain(&r.truth).flat_map(|v| v.to_le_bytes()).collect();
            fs::write(out_dir.join(format!("{slug}_resid_truth.f64")), bytes)?;
            let bytes: Vec<u8> = r.ex.iter().flat_map(|v| v.to_le_bytes()).collect();
            fs::write(out_dir.join(format!("{slug}_v3_raw.f64")), bytes)?;
        }
        let ad = compare(&r.adaa.0, if box_out { &g_adaa.1 } else { &g_adaa.0 }, &r.truth, gt, nfft, true);
        let bb_score = r.bb.as_ref().map(|(y, _)| score(&compare(y, &flat, &r.truth, gt, nfft, false)));
        let bb_cell = match (&r.bb, bb_score) {
            (Some((_, note)), Some(sc)) => format!("{sc:.1} (gain fitted; {note})"),
            _ => "— (no equivalent oscillator)".to_string(),
        };
        let sx = score(&ex);
        // the four-voice engine: its score, and how far it is from the engine for one voice
        let sf = score(&compare(&r.four.0, &g_v3, &r.truth, gt, nfft, true));
        let power = |x: &mut dyn Iterator<Item = f64>| x.map(|x| x * x).sum::<f64>().max(1e-300);
        let apart = 10.0
            * (power(&mut r.four.0.iter().zip(&r.ex).map(|(a, b)| a - b)) / power(&mut r.ex.iter().copied())).log10();
        let bl_scores: Option<[(f64, f64); 2]> = r.bl.as_ref().map(|b| {
            b.each_ref().map(|(y, t)| {
                let c = compare(y, &g_hb, &r.truth, gt, nfft, true);
                (score(&c), *t)
            })
        });
        let fd_scores: Option<Vec<(&str, f64, f64)>> = r.fd.as_ref().map(|v| {
            v.iter()
                .map(|(name, y, t)| {
                    let c = compare(y, &g_hb, &r.truth, gt, nfft, false);
                    println!("     case {:2}: FunDSP {name}: first 0.2 s {:.1} dB", idx + 1, c.snr_first_db);
                    (*name, score(&c), *t)
                })
                .collect()
        });
        let fd_cell = fd_scores.as_ref().map_or("—".to_string(), |v| {
            v.iter().map(|(n, s, t)| format!("{n} {s:.1} ({t:.2} s)")).collect::<Vec<_>>().join("; ")
        });
        let fa_scores: Option<Vec<(&str, f64, f64)>> = r.fa.as_ref().map(|v| {
            v.iter()
                .map(|(name, y, t)| {
                    let c = compare(y, &g_hb, &r.truth, gt, nfft, false);
                    println!("     case {:2}: Faust {name}: first 0.2 s {:.1} dB", idx + 1, c.snr_first_db);
                    (*name, score(&c), *t)
                })
                .collect()
        });
        if let Some(v) = &fa_scores {
            for (n, sc, t) in v {
                println!("     case {:2}: Faust {n} {sc:6.1} dB ({t:.2} s)", idx + 1);
            }
        }
        if let Some(v) = &fd_scores {
            for (n, sc, _) in v {
                println!("     case {:2}: FunDSP {n} {sc:6.1} dB", idx + 1);
            }
        }
        {
            let opt = |v: Option<f64>| v.map_or(String::new(), |x| format!("{x:.1}"));
            let best_of = |s: &Option<Vec<(&'static str, f64, f64)>>| {
                s.as_ref().and_then(|v| v.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|x| (x.0, x.1)))
            };
            let best = best_of(&fd_scores);
            let fbest = best_of(&fa_scores);
            csv.push_str(&format!(
                "{},{slug},{:.1},{:.1},{},{},{},{},{},{},{},{:.2},{:.2},{},{},{sf:.1},{apart:.1}\n",
                idx + 1, score(&ex), score(&ad),
                opt(bl_scores.map(|b| b[0].0)), opt(bl_scores.map(|b| b[1].0)),
                opt(best.map(|b| b.1)), best.map_or(String::new(), |b| b.0.replace(',', ";")),
                opt(fbest.map(|b| b.1)), fbest.map_or(String::new(), |b| b.0.replace(',', ";")), opt(bb_score),
                r.secs, r.adaa.1,
                bl_scores.map_or(String::new(), |b| format!("{:.2}", b[0].1)), bl_scores.map_or(String::new(), |b| format!("{:.2}", b[1].1)),
            ));
            println!("     case {:2}: ADAA 2x {:6.1} dB", idx + 1, score(&ad));
        }
        let bl_cell = |i: usize| bl_scores.map_or("—".to_string(), |b| format!("{:.1} ({:.2} s)", b[i].0, b[i].1));
        let _ = bb_cell;
        let fa_cell = fa_scores.as_ref().map_or("—".to_string(), |v| {
            v.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map_or("—".to_string(), |(n, s, _)| format!("{s:.1} ({n})"))
        });
        report.push_str(&format!(
            "| `{slug}` | {} | **{sx:.1}** | {:.1} | {} | {} | {fd_cell} | {fa_cell} | {:.2} |\n",
            case.desc, score(&ad), bl_cell(0), bl_cell(1), r.secs
        ));
        if let Some(b) = bl_scores {
            println!("     case {:2}: polyBLEP 2x {:6.1} | sinc-BLEP 2x {:6.1} dB", idx + 1, b[0].0, b[1].0);
        }
        println!("     case {:2}: v3 {sx:6.1} dB | cpu {:.2} s", idx + 1, r.secs);
        println!(
            "     case {:2}: v3, four voices {sf:6.1} dB | cpu {:.2} s a voice | {apart:.1} dB from v3",
            idx + 1, r.four.1
        );

        // One common gain per case (loudest file at -1 dBFS) keeps the files nullable.
        let mut pk = peak(&r.ex).max(peak(&r.truth));
        if let Some((y, _)) = &r.bb {
            pk = pk.max(peak(y));
        }
        let g = 10f64.powf(-1.0 / 20.0) / pk.max(1e-12);
        let scaled = |x: &[f64]| x.iter().map(|v| v * g).collect::<Vec<_>>();
        let w = |name: &str, x: &[f64]| write_wav_f32(&out_dir.join(format!("{slug}_{name}.wav")), &scaled(x), FS_BASE as u32);
        w("cb_spmp_v3", &r.ex)?;
        w("cb_spmp_v3_aligned", &ex.a_aligned)?;
        w("diff_v3_vs_reference", &ex.residual)?;
        w(&format!("reference_{}x", truth.os), &r.truth)?;
        w("adaa_2x", &r.adaa.0)?;
        if let Some((y, _)) = &r.bb {
            w("bluebox", y)?;
        }
        if let Some([(p, _), (q, _)]) = &r.bl {
            w("polyblep_2x", p)?;
            w("sincblep_2x", q)?;
        }
        if let Some(v) = &r.fd {
            for (n, y, _) in v {
                w(&format!("fundsp_{}", n.replace(' ', "_")), y)?;
            }
        }
        if let Some(v) = &r.fa {
            for (n, y, _) in v {
                let n: String = n.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
                w(&format!("faust_{n}"), y)?;
            }
        }
    }

    report.push_str(
        "\nFiles per case: `*_cb_spmp_v3.wav` (raw output), `*_cb_spmp_v3_aligned.wav` (shifted by its \
         measured delay and band-limited to 19 kHz, so it nulls against the reference sample by sample), \
         `*_reference_4096x.wav`, `*_diff_v3_vs_reference.wav` (v3's in-band error), and each compared \
         engine's output. All files of one case share one gain (loudest at -1 dBFS), so the diff file shows \
         the error at its true level.\n",
    );
    fs::write(out_dir.join("SHOOTOUT_REPORT.md"), &report)?;
    fs::write(out_dir.join("results.csv"), &csv)?;
    println!("Done: output_wavs/SHOOTOUT_REPORT.md and the WAVs.");
    Ok(())
}

#[path = "bluebox_adapter.rs"]
mod bluebox_adapter;
#[path = "fundsp_adapter.rs"]
mod fundsp_adapter;
#[path = "faust_adapter.rs"]
mod faust_adapter;
#[path = "blep.rs"]
mod blep;
#[path = "coupled.rs"]
mod coupled;
#[path = "four.rs"]
mod four;

// ---------------------------------------------------------------------------------------
// Control laws shared identically by every engine (seconds, Hz)
// ---------------------------------------------------------------------------------------

/// Instantaneous signed TZFM frequency law and the two control values of cases 1-8.
#[inline(always)]
/// A step sequence with glides: `values[k]` on step `k`, crossing each step boundary along a
/// tanh of width `g` s. Only the nearest boundary is evaluated: the others' tanh is exactly ±1
/// in f64 when `g` is under step/40, so this is the full analytic sum.
fn glide_seq(t: f64, step: f64, values: &[f64], g: f64) -> f64 {
    let k = (t / step).round().max(1.0) as usize;
    let n = values.len();
    let (a, b) = (values[(k - 1) % n], values[k % n]);
    a + (b - a) * 0.5 * (1.0 + ((t - k as f64 * step) / g).tanh())
}

/// A per-step envelope: a log-normal bump `exp(−ln²(τ/τp)/(2s²))` from each step start (all
/// derivatives vanish at the onset, so the law is C∞ across retriggers). The last four steps
/// are summed; the dropped tails are under 1e-9.
fn step_env(t: f64, step: f64, tp: f64, s: f64) -> f64 {
    let kf = (t / step).floor() as i64;
    (kf - 3..=kf)
        .filter(|&k| k >= 0)
        .map(|k| {
            let tau = t - k as f64 * step;
            if tau <= 0.0 {
                0.0
            } else {
                let l = (tau / tp).ln();
                (-l * l / (2.0 * s * s)).exp()
            }
        })
        .sum()
}

/// Modulation-depth scale for the complexity sweep (`SHOOTOUT_DEPTH`, default 1): multiplies
/// every case's FM deviation, sync-leader swing, coupling and feedback depth.
fn depth() -> f64 {
    static D: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *D.get_or_init(|| std::env::var("SHOOTOUT_DEPTH").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0))
}

/// The complex-modulation cases (14–17): `(f₀, dev, m, control)` with frequency `f₀ + dev·m`,
/// in the form a single TZFM voice takes (Bluebox renders the same law).
fn complex_parts(case_idx: usize, t: f64, dur: f64) -> (f64, f64, f64, f64) {
    let prog = (t / dur).clamp(0.0, 1.0);
    match case_idx {
        13 => {
            let f0 = glide_seq(t, 0.25, &[110.0, 146.83, 98.0, 164.81, 130.81, 196.0, 87.31, 220.0], 0.006);
            let m = (TAU * 331.7 * t + 2.2 * (TAU * 97.3 * t).sin()).sin();
            let dev = 400.0 + 6000.0 * step_env(t, 0.25, 0.012, 0.7) * (0.6 + 0.4 * (TAU * 0.7 * t).sin());
            (f0, depth() * dev, m, 0.5)
        }
        14 => {
            let f0 = 392.0 + 60.0 * (TAU * 5.3 * t).sin();
            let m = ((TAU * 523.1 * t).sin() + 0.6 * (TAU * 787.9 * t + 0.4).sin() + 0.4 * (TAU * 1201.3 * t + 1.1).sin()) / 2.0;
            let dev = 7000.0 * prog * (0.5 + 0.5 * (TAU * 1.5 * t).sin().powi(2));
            (f0, depth() * dev, m, 0.5)
        }
        15 => {
            let step = 1.0 / 6.0;
            let f0 = glide_seq(t, step, &[82.41, 123.47, 110.0, 164.81, 98.0, 146.83, 73.42, 130.81, 87.31, 196.0, 103.83, 155.56], 0.004);
            let m = (TAU * 1873.1 * t).sin() * (0.6 + 0.4 * (TAU * 0.9 * t).cos()) + 0.3 * (TAU * 211.0 * t).sin();
            let dev = 3500.0 * (0.3 + 0.7 * step_env(t, step, 0.01, 0.6));
            let duty = glide_seq(t, step, &[0.5, 0.2, 0.7, 0.35, 0.82, 0.15, 0.6, 0.3, 0.75, 0.25, 0.45, 0.65], 0.008) + 0.08 * (TAU * 3.7 * t).sin();
            (f0, depth() * dev, m, duty)
        }
        16 => {
            let f0 = glide_seq(t, 0.25, &[1500.0, 3200.0, 2100.0, 4400.0, 1800.0, 5200.0, 2600.0, 3900.0], 0.01) + 300.0 * (TAU * 7.1 * t).sin();
            (f0, depth() * 1100.0, (TAU * 2311.7 * t).sin(), 0.5)
        }
        _ => (0.0, 0.0, 0.0, 0.5),
    }
}

/// The hard-sync leader's frequency for a sync case.
fn lead_of(case_idx: usize, t: f64) -> f64 {
    if case_idx == 16 { 261.6 + depth() * 1800.0 * (TAU * 431.7 * t + 1.3 * (TAU * 59.9 * t).sin()).sin() } else { lead_hz(t) }
}

fn mod_freq_hz_at_time(case_idx: usize, t_sec: f64, dur_sec: f64) -> (f64, f64, f64) {
    let progress = (t_sec / dur_sec).clamp(0.0, 1.0);
    match case_idx {
        13..=16 => {
            let (f0, dev, m, c) = complex_parts(case_idx, t_sec, dur_sec);
            (f0 + dev * m, c, 1.0)
        }
        0 => {
            let tz_depth = depth() * (2000.0 + 16_000.0 * progress);
            (911.3 + tz_depth * (TAU * 2741.9 * t_sec).sin(), 0.5, 1.0)
        }
        1 => {
            let tz_depth = depth() * (4000.0 + 38_000.0 * progress);
            (613.7 + tz_depth * (TAU * 3411.3 * t_sec).sin(), 0.5, 1.0)
        }
        4 => (2197.4 + 6600.0 * progress, 0.5, 1.0),
        5 => {
            let sym = 0.50 - 0.42 * progress; // morphs 0.50 -> 0.08
            (733.1 + (depth() * 9500.0 * progress) * (TAU * 1913.7 * t_sec).sin(), sym, 1.0)
        }
        6 => {
            let duty = 0.50 + 0.42 * (TAU * 610.0 * t_sec).sin();
            let pam = 0.35 + 0.65 * (0.5 + 0.5 * (TAU * 115.0 * t_sec).cos());
            (541.7 + depth() * 7500.0 * (TAU * 1619.3 * t_sec).sin(), duty, pam)
        }
        7 => {
            let drive = 1.0 + 8.5 * progress;
            (419.3 + depth() * 4200.0 * (TAU * 1289.7 * t_sec).sin(), drive, 0.18)
        }
        8 | 9 => (STATIC_SAW_HZ, 0.5, 1.0),
        _ => (440.0, 0.5, 1.0),
    }
}

/// Hard-sync leader of case 5.
fn lead_hz(t: f64) -> f64 {
    483.1 + depth() * 2400.0 * (TAU * 719.3 * t).sin()
}

/// ADSR on a step: linear attack, exponential decay to sustain, exponential release from
/// the gate. `tt` is the time since the step start; the segment is chosen by `tt_mid` (the
/// midpoint of the integration interval, which never straddles a breakpoint), so each
/// segment's formula is continued analytically up to its ends.
struct Adsr {
    att: f64,
    gate: f64,
    td: f64,
    sus: f64,
    tr: f64,
}

impl Adsr {
    fn at(&self, tt: f64, tt_mid: f64) -> f64 {
        if tt_mid < self.att {
            tt / self.att
        } else if tt_mid < self.gate {
            self.sus + (1.0 - self.sus) * (-(tt - self.att) / self.td).exp()
        } else {
            (self.sus + (1.0 - self.sus) * (-(self.gate - self.att) / self.td).exp()) * (-(tt - self.gate) / self.tr).exp()
        }
    }
}

/// A step sequencer: `(value, tt, tt_mid)` of the step containing `mid`.
struct Seq {
    step: f64,
    values: &'static [f64],
}

impl Seq {
    fn locate(&self, t: f64, mid: f64) -> (f64, f64, f64) {
        let k = (mid / self.step).floor().max(0.0);
        (self.values[(k as usize) % self.values.len()], t - k * self.step, mid - k * self.step)
    }
}

const SEQ11: Seq = Seq { step: 0.25, values: &[110.0, 164.81, 130.81, 196.0, 98.0, 146.83, 220.0, 123.47] };
const ENV11: [Adsr; 3] = [
    Adsr { att: 0.004, gate: 0.17, td: 0.08, sus: 0.30, tr: 0.03 },
    Adsr { att: 0.004, gate: 0.17, td: 0.05, sus: 0.20, tr: 0.03 },
    Adsr { att: 0.004, gate: 0.17, td: 0.03, sus: 0.10, tr: 0.03 },
];
const SEQ12: Seq = Seq { step: 0.5, values: &[0.35, 1.0, 0.6, 0.85] };
const SEQ13: Seq = Seq { step: 1.0 / 3.0, values: &[130.81, 196.0, 164.81, 246.94, 110.0, 220.0] };
const ENV13: Adsr = Adsr { att: 0.02, gate: 0.25, td: 0.10, sus: 0.50, tr: 0.04 };

/// Control-law breakpoints of a case strictly inside `(t0, t1)` (seconds), appended.
fn breaks(idx: usize, t0: f64, t1: f64, out: &mut Vec<f64>) {
    let (step, offs): (f64, &[f64]) = match idx {
        10 => (SEQ11.step, &[0.0, 0.004, 0.17]),
        11 => (SEQ12.step, &[0.0]),
        12 => (SEQ13.step, &[0.0, 0.02, 0.25]),
        _ => return,
    };
    let k0 = (t0 / step).floor() as i64 - 1;
    let k1 = (t1 / step).floor() as i64;
    for k in k0..=k1 {
        for off in offs {
            let b = k as f64 * step + off;
            if b > t0 && b < t1 && b > 0.0 {
                out.push(b);
            }
        }
    }
    out.sort_by(f64::total_cmp);
}

/// The cases defined as an oscillator network's ODE.
fn is_ode(idx: usize) -> bool {
    matches!(idx, 2 | 3 | 10 | 11 | 12)
}

/// Components of the ODE state that are phases (the others are momenta).
fn ode_phases(idx: usize) -> [bool; 4] {
    match idx {
        2 | 12 => [true, false, false, false],
        _ => [true; 4],
    }
}

/// Output mix of an ODE case: `(component, sine?, weight)`.
fn ode_out(idx: usize) -> &'static [(usize, bool, f64)] {
    match idx {
        2 => &[(0, false, 1.0)],
        3 => &[(0, false, 0.5), (1, false, 0.5)],
        10 => &[(0, true, 1.0)],
        11 => &[(0, false, 0.5), (2, true, 0.5)],
        12 => &[(0, true, 0.5), (0, false, 0.5)],
        _ => &[],
    }
}

/// Lorentz-bounded velocity of the inertial self-FM: `p / √(1 + (p/Ω)²)`, Ω = 0.44·fs_2x.
fn lorentz(p: f64) -> f64 {
    p / (1.0 + (p / (0.44 * FS_2X)).powi(2)).sqrt()
}

/// Right-hand side `dy/dt` (cycles/s, Hz/s) of an ODE case at time `t` s; the control
/// segment is the one containing `mid`.
fn ode_rhs(idx: usize, t: f64, mid: f64, dur: f64, y: &[f64]) -> [f64; 4] {
    let s = cb_spmp_handover::simd::sin_cycles;
    let prog = (t / dur).clamp(0.0, 1.0);
    let tau_d = 2.5 / FS_2X;
    match idx {
        2 => {
            let beta = depth() * 14.0 * prog * 480.0;
            [480.0 + lorentz(y[1]), (beta * s(y[0]) - y[1]) / tau_d, 0.0, 0.0]
        }
        3 => {
            let d = depth() * 16_000.0 * prog;
            [523.25 + d * s(y[1]), 783.99 + 0.85 * d * s(y[0]), 0.0, 0.0]
        }
        10 => {
            let (f, tt, ttm) = SEQ11.locate(t, mid);
            let k = depth();
            let (eb, ec, ed) = (k * ENV11[0].at(tt, ttm), k * ENV11[1].at(tt, ttm), k * ENV11[2].at(tt, ttm));
            [
                f + 18.0 * f * eb * s(y[1]),
                2.0 * f + 10.0 * f * ec * s(y[2]),
                3.51 * f + 6.0 * f * ed * s(y[3]),
                5.015 * f,
            ]
        }
        11 => {
            let (lvl, tt, _) = SEQ12.locate(t, mid);
            let d = depth() * 1200.0 * lvl * (0.4 + 0.6 * (-tt / 0.15).exp());
            // phase-difference (Kuramoto) coupling: the flow on the phase-difference torus is
            // two-dimensional, so the ring locks and unlocks but never turns chaotic
            [
                220.0 + d * s(y[2] - y[0]),
                331.7 + 0.8 * d * s(y[0] - y[1]),
                497.3 + 0.65 * d * s(y[1] - y[2]),
                0.0,
            ]
        }
        12 => {
            let (f, tt, ttm) = SEQ13.locate(t, mid);
            let beta = depth() * 0.92 * f * ENV13.at(tt, ttm);
            [f + lorentz(y[1]), (beta * s(y[0]) - y[1]) / tau_d, 0.0, 0.0]
        }
        _ => [0.0; 4],
    }
}

/// Whether the accurate references' output is a box mean (its sinc droop is part of their
/// gain); the folder (case 8) is point-sampled.
fn box_output(idx: usize) -> bool {
    idx != 7
}

// ---------------------------------------------------------------------------------------
// CB-SPMP v3
// ---------------------------------------------------------------------------------------

/// Renders a case with CB-SPMP v3. Tick `j` covers 2x time `[j − 1, j]`. Analytic laws:
/// every phase piece is the Gauss collocation polynomial of `φ' = ω` ([`PhaseClock`]), the
/// clocks pre-rolled so that every phase is 0 at `t = 0`; controls (duty, PAM, symmetry) are
/// degree-6 Gauss interpolants on the tick. Networks: the ODE is collocated on 4 sub-steps
/// per tick plus every control breakpoint, from rest at `t = 0`.
fn render_v3_case(idx: usize, n_samples: usize, filt: &V3Filter) -> Vec<f64> {
    let dur = (n_samples as f64) / FS_BASE;
    let mut st = V3Stream::default();
    let mut out = Vec::with_capacity(n_samples);
    let hz = |f: &dyn Fn(f64) -> f64, t: f64| f(t / FS_2X) / FS_2X;
    let f_main = |t: f64| mod_freq_hz_at_time(idx, t, dur).0;
    let law_main = |t: f64| hz(&f_main, t);
    let lead_law = |t: f64| lead_of(idx, t);
    let law_lead = |t: f64| hz(&lead_law, t);
    let start = |law: &dyn Fn(f64) -> f64| {
        let mut c = PhaseClock::default();
        let g = c.tick(-1.0, law);
        PhaseClock { phi: -(g.eval(1.0) - g.eval(0.0)), comp: 0.0 }
    };
    let mut clock = start(&law_main);
    let mut lead = start(&law_lead);
    let ctl = |k: usize, t0: f64| {
        PhasePoly::interp(
            &|u: f64| {
                let (_, a, b) = mod_freq_hz_at_time(idx, (t0 + u) / FS_2X, dur);
                if k == 1 { a } else { b }
            },
            0.0,
            1.0,
        )
    };
    let ph = ode_phases(idx);
    let mut o2 = OdeOsc::<2>::new([0.0; 2], [ph[0], ph[1]]);
    let mut o3 = OdeOsc::<3>::new([0.0; 3], [true; 3]);
    let mut o4 = OdeOsc::<4>::new([0.0; 4], [true; 4]);
    // V3_MAX_LEVEL caps the ODE voices' defect-control level (CPU bound vs accuracy)
    if let Some(ml) = std::env::var("V3_MAX_LEVEL").ok().and_then(|v| v.parse().ok()) {
        (o2.max_level, o3.max_level, o4.max_level) = (ml, ml, ml);
    }
    // BENCH_V3 also records the CPU time of every 64-sample output block
    let timing = std::env::var("BENCH_V3").is_ok();
    let mut block_t = Instant::now();
    // per-tick buffers, reused: the loop allocates nothing once they have grown
    let mut sync = Vec::new();
    let mut bk = Vec::new();
    let mut g1: Vec<PhasePoly> = Vec::with_capacity(4);
    let mut gl: Vec<PhasePoly> = Vec::with_capacity(4);
    let mut cuts: Vec<f64> = Vec::with_capacity(16);
    let mut cut_scratch: Vec<f64> = Vec::with_capacity(16);
    let mut sp: Vec<(f64, f64)> = Vec::with_capacity(16);
    let mut p2: Vec<[PhasePoly; 2]> = Vec::with_capacity(16);
    let mut p3: Vec<[PhasePoly; 3]> = Vec::with_capacity(16);
    let mut pieces: Vec<[PhasePoly; 4]> = Vec::with_capacity(16);
    let nsub: usize = std::env::var("V3_NSUB").ok().and_then(|v| v.parse().ok()).unwrap_or(2);
    for j in 0..2 * n_samples {
        let t0 = j as f64 - 1.0;
        let one = [(0.0, 1.0)];
        if !is_ode(idx) {
            clock.pieces_into(t0, &one, &law_main, &mut g1);
        }
        let mu = match idx {
            0 | 8 | 13 => exact::project_tick(&g1, &Shape::Saw, &[]).0,
            1 | 9 => exact::project_tick(&g1, &Shape::Sine, &[]).0,
            4 | 16 => {
                lead.pieces_into(t0, &one, &law_lead, &mut gl);
                sync.clear();
                exact::sync_events(&gl, 0.0, TzSyncMode::Bidirectional, &mut sync);
                let (m, end) = exact::project_tick(&g1, &Shape::Saw, &sync);
                clock.phi = end.rem_euclid(1.0);
                m
            }
            5 | 14 => {
                let shape = Shape::Triangle { sym: ctl(1, t0) };
                exact::project_tick(&g1, &shape, &[]).0
            }
            6 | 15 => {
                let shape = Shape::Pulse { duty: ctl(1, t0), pam: ctl(2, t0), dc_balanced: idx == 6 };
                exact::project_tick(&g1, &shape, &[]).0
            }
            7 => {
                let (_, d0, bias) = mod_freq_hz_at_time(7, t0 / FS_2X, dur);
                let (_, d1, _) = mod_freq_hz_at_time(7, (t0 + 1.0) / FS_2X, dur);
                let shape = Shape::Folder { drive0: d0, drive1: d1, bias };
                exact::project_tick(&g1, &shape, &[]).0
            }
            _ if is_ode(idx) && t0 < 0.0 => [0.0; MOMENTS],
            _ if is_ode(idx) => {
                bk.clear();
                breaks(idx, t0 / FS_2X, (t0 + 1.0) / FS_2X, &mut bk);
                cuts.clear();
                cuts.extend(bk.iter().map(|b| b * FS_2X - t0));
                exact::spans_into(nsub, &cuts, &mut cut_scratch, &mut sp);
                let sp = &sp[..];
                let mid_of = |u: f64| {
                    let (a, b) = sp.iter().copied().find(|&(a, b)| u >= a && u < b).unwrap_or(*sp.last().unwrap());
                    t0 + 0.5 * (a + b)
                };
                match idx {
                    2 | 3 | 12 => {
                        let f = |t: f64, z: &[f64; 2]| {
                            let r = ode_rhs(idx, t / FS_2X, mid_of(t - t0) / FS_2X, dur, z);
                            [r[0] / FS_2X, r[1] / FS_2X]
                        };
                        o2.tick_into(t0, sp, &f, &mut p2);
                        pieces.clear();
                        pieces.extend(p2.iter().map(|q| [q[0], q[1], q[0], q[0]]));
                    }
                    11 => {
                        let f = |t: f64, z: &[f64; 3]| {
                            let r = ode_rhs(idx, t / FS_2X, mid_of(t - t0) / FS_2X, dur, z);
                            [r[0] / FS_2X, r[1] / FS_2X, r[2] / FS_2X]
                        };
                        o3.tick_into(t0, sp, &f, &mut p3);
                        pieces.clear();
                        pieces.extend(p3.iter().map(|q| [q[0], q[1], q[2], q[0]]));
                    }
                    _ => {
                        let f = |t: f64, z: &[f64; 4]| ode_rhs(idx, t / FS_2X, mid_of(t - t0) / FS_2X, dur, z).map(|r| r / FS_2X);
                        o4.tick_into(t0, sp, &f, &mut pieces);
                    }
                }
                let mut mu = [0.0; MOMENTS];
                for &(comp, sine, w) in ode_out(idx) {
                    gl.clear();
                    gl.extend(pieces.iter().map(|p| p[comp]));
                    let shape = if sine { Shape::Sine } else { Shape::Saw };
                    let (m, _) = exact::project_tick(&gl, &shape, &[]);
                    for d in 0..MOMENTS {
                        mu[d] = w.mul_add(m[d], mu[d]);
                    }
                }
                mu
            }
            _ => [0.0; MOMENTS],
        };
        if let Some(v) = st.push(filt, &mu) {
            out.push(0.85 * v);
        }
        if timing && j % 128 == 127 {
            let now = Instant::now();
            let lvl = o2.level().max(o3.level()).max(o4.level());
            BLOCKS.with(|b| b.borrow_mut().push(((now - block_t).as_secs_f64(), lvl)));
            block_t = now;
        }
    }
    // a recovery is a collocation solve that failed and was retried or held (see OdeOsc)
    let rec = o2.recoveries + o3.recoveries + o4.recoveries;
    if timing || rec > 0 {
        eprintln!("  case {}: {rec} ODE recoveries", idx + 1);
    }
    out
}

thread_local! {
    /// (CPU seconds, ODE level) of each 64-sample block, when BENCH_V3 is set.
    static BLOCKS: std::cell::RefCell<Vec<(f64, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

// ---------------------------------------------------------------------------------------
// Oversampled references
// ---------------------------------------------------------------------------------------

struct Reference {
    os: usize,
    boxed: bool,
    fir: Vec<f64>,
}

impl Reference {
    /// `boxed` references (the truth, the ideal 256x) get a −200 dB Kaiser decimator
    /// (96·os − 1 taps, cut-off 23.5 kHz, β = 21: transition 19.8 - 27.2 kHz); the naive
    /// 256x keeps the handover's (32·os − 1 taps, 22 kHz, β = 12.6).
    fn new(os: usize, boxed: bool) -> Self {
        let fir = if boxed { build_kaiser_decimator(os, 96, 23_500.0, 21.0) } else { build_kaiser_decimator(os, 32, 22_000.0, 12.6) };
        Self { os, boxed, fir }
    }

    /// The decimator's gain at the FFT bins (`.0`), and that times the box filter's droop
    /// `sinc(f / fs_os)` (`.1`) for box-mean outputs.
    fn gain(&self, nfft: usize) -> (Vec<f64>, Vec<f64>) {
        let g = ref_fir_gain(&self.fir, self.os, nfft);
        let fs_os = FS_BASE * self.os as f64;
        let gb = g
            .iter()
            .enumerate()
            .map(|(k, gk)| {
                let x = PI * (k as f64 * FS_BASE / nfft as f64) / fs_os;
                if self.boxed && x > 0.0 { gk * x.sin() / x } else { *gk }
            })
            .collect();
        (g, gb)
    }
}

fn build_kaiser_decimator(os: usize, taps_per_os: usize, fc_hz: f64, beta: f64) -> Vec<f64> {
    let fs_os = FS_BASE * os as f64;
    let n_taps = os * taps_per_os - 1;
    let half = ((n_taps - 1) / 2) as f64;
    let fc = fc_hz / fs_os;
    let i0_b = bessel_i0(beta);
    let mut h = vec![0.0_f64; n_taps];
    let mut sum = 0.0;
    for (i, val) in h.iter_mut().enumerate() {
        let t = (i as f64) - half;
        let r = (t / (half + 1.0)).clamp(-1.0, 1.0);
        let win = bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0_b;
        let arg = 2.0 * PI * fc * t;
        let sinc = if arg.abs() < 1e-12 { 1.0 } else { arg.sin() / arg };
        *val = 2.0 * fc * sinc * win;
        sum += *val;
    }
    for val in &mut h {
        *val /= sum;
    }
    h
}

/// Periodic antiderivatives (zero-mean waveforms, so each is 1-periodic and continuous).
mod antideriv {
    use std::f64::consts::TAU;
    /// saw `2 frac(x) − 1`
    pub fn saw(x: f64) -> f64 {
        let f = x - x.floor();
        f * f - f
    }
    /// triangle rising −1 → 1 on [0, s), falling 1 → −1 on [s, 1)
    pub fn tri(x: f64, s: f64) -> f64 {
        let f = x - x.floor();
        if f < s { -f + f * f / s } else { let y = f - s; y - y * y / (1.0 - s) }
    }
    /// DC-balanced pulse: 2(1 − d) on [0, d), −2d on [d, 1)
    pub fn pulse(x: f64, d: f64) -> f64 {
        let f = x - x.floor();
        if f < d { 2.0 * (1.0 - d) * f } else { 2.0 * d * (1.0 - d) - 2.0 * d * (f - d) }
    }
    /// sine `sin 2πx`
    pub fn sine(x: f64) -> f64 {
        -(TAU * x).cos() / TAU
    }
}

/// Exact mean of a waveform (given by its periodic antiderivative `big_f` and its value
/// `w`) over one sub-tick whose phase moves linearly from `p0` to `p1` (unwrapped), or the
/// classic point sample at the end of the sub-tick.
fn sample(big_f: &dyn Fn(f64) -> f64, w: &dyn Fn(f64) -> f64, p0: f64, p1: f64, boxed: bool) -> f64 {
    if !boxed {
        return w(p1);
    }
    let dp = p1 - p0;
    if dp.abs() < 1e-9 {
        w(0.5 * (p0 + p1))
    } else {
        // shift both ends by the same integer to keep the arguments small
        let k = p0.floor();
        (big_f(p1 - k) - big_f(p0 - k)) / dp
    }
}

/// Exact mean over the unit interval of `a(s)·frac(x(s))`, with `x` and `a` linear from
/// `(x0, a0)` to `(x1, a1)`: the interval is split where `x` crosses an integer, and on each
/// piece the integrand is a quadratic, which Simpson's rule integrates exactly.
fn lin_frac_mean(x0: f64, x1: f64, a0: f64, a1: f64) -> f64 {
    let dx = x1 - x0;
    let mut cuts = vec![0.0];
    if dx != 0.0 {
        let (lo, hi) = (x0.min(x1), x0.max(x1));
        let mut k = lo.floor() + 1.0;
        while k < hi {
            cuts.push((k - x0) / dx);
            k += 1.0;
        }
        if dx < 0.0 {
            cuts[1..].reverse();
        }
    }
    cuts.push(1.0);
    let mut acc = 0.0;
    for w in cuts.windows(2) {
        let (sa, sb) = (w[0], w[1]);
        if sb <= sa {
            continue;
        }
        let sm = 0.5 * (sa + sb);
        let k = (x0 + dx * sm).floor();
        let g = |s: f64| (a0 + (a1 - a0) * s) * (x0 + dx * s - k);
        acc += (sb - sa) / 6.0 * (g(sa) + 4.0 * g(sm) + g(sb));
    }
    acc
}

fn saw_at(x: f64) -> f64 {
    2.0 * (x - x.floor()) - 1.0
}

fn sine_at(x: f64) -> f64 {
    (TAU * x).sin()
}

/// Streaming oversampled reference generator (a ring of the decimator's length).
///
/// With `boxed`, every sub-tick holds the waveform's **exact mean** over the sub-tick
/// (phase linear across it), controls are taken at the sub-tick midpoint, the phase is
/// advanced by Simpson's rule on the frequency law or by RK4 on the network's ODE (split at
/// every control breakpoint). Without, it is the classic oscillator: point samples, the
/// accumulator `phi += f·h`, forward Euler on the networks.
fn render_reference_case(case_idx: usize, n_samples: usize, r: &Reference) -> Vec<f64> {
    let (os, boxed, fir) = (r.os, r.boxed, &r.fir);
    let fs_os = FS_BASE * os as f64;
    let h = 1.0 / fs_os;
    let dur = (n_samples as f64) / FS_BASE;
    let ring_len = fir.len().next_power_of_two();
    let mut hist = vec![0.0_f64; ring_len];
    let mut wr = 0_usize;

    let mut phi_a = 0.0_f64;
    let mut phi_b = 0.0_f64;
    let mut momentum = 0.0_f64;
    let mut y = [0.0_f64; 4];
    // Kahan compensations of the accurate references' state sums
    let mut yc = [0.0_f64; 4];
    let (mut ca, mut cb) = (0.0_f64, 0.0_f64);
    let mut bk: Vec<f64> = Vec::new();
    let gamma_256 = (-0.5 / (2.5 * (os as f64 / 2.0))).exp(); // CB-SPMP damping τ_d = 2.5 2x-ticks
    let adv = |f: &dyn Fn(f64) -> f64, t: f64| {
        if boxed { (f(t) + 4.0 * f(t + 0.5 * h) + f(t + h)) * h / 6.0 } else { f(t) * h }
    };
    let saw_mean = |p0: f64, p1: f64| sample(&antideriv::saw, &saw_at, p0, p1, boxed);
    let sine_mean = |p0: f64, p1: f64| sample(&antideriv::sine, &sine_at, p0, p1, boxed);
    let ph = ode_phases(case_idx);

    let mut out = Vec::with_capacity(n_samples);
    for n in 0..n_samples {
        for sub in 0..os {
            let tick = (n * os + sub) as f64;
            let t_sec = tick / fs_os;
            // controls: the midpoint for accurate references, the sub-tick start for the naive
            let t_ctl = if boxed { t_sec + 0.5 * h } else { t_sec };
            let prog = (t_sec / dur).clamp(0.0, 1.0);

            let sample_os = match case_idx {
                _ if is_ode(case_idx) && boxed => {
                    // RK4 on the ODE, split at the control breakpoints
                    // step offsets within the sub-tick: 0, breakpoints, h (exact h when
                    // there is no breakpoint; never a difference of absolute times)
                    bk.clear();
                    breaks(case_idx, t_sec, t_sec + h, &mut bk);
                    let mut offs = vec![0.0];
                    offs.extend(bk.iter().map(|b| b - t_sec));
                    offs.push(h);
                    let y0 = y;
                    for w in offs.windows(2) {
                        let (oa, ob) = (w[0], w[1]);
                        let hh = ob - oa;
                        let ta = t_sec + oa;
                        let mid = ta + 0.5 * hh;
                        let f = |t: f64, z: &[f64; 4]| ode_rhs(case_idx, t, mid, dur, z);
                        let k1 = f(ta, &y);
                        let k2 = f(ta + 0.5 * hh, &std::array::from_fn(|i| y[i] + 0.5 * hh * k1[i]));
                        let k3 = f(ta + 0.5 * hh, &std::array::from_fn(|i| y[i] + 0.5 * hh * k2[i]));
                        let k4 = f(ta + hh, &std::array::from_fn(|i| y[i] + hh * k3[i]));
                        for i in 0..4 {
                            kahan_add(&mut y[i], &mut yc[i], hh / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]));
                        }
                    }
                    let mut s = 0.0;
                    for &(c, sine, wgt) in ode_out(case_idx) {
                        s += wgt * if sine { sine_mean(y0[c], y[c]) } else { saw_mean(y0[c], y[c]) };
                    }
                    for i in 0..4 {
                        if ph[i] {
                            y[i] = y[i].rem_euclid(1.0);
                        }
                    }
                    s
                }
                2 => {
                    // Lorentz-bounded self-TZFM, two-stage momentum law per sub-tick
                    let beta_hz = depth() * 14.0 * prog * 480.0;
                    momentum = gamma_256 * momentum + (1.0 - gamma_256) * beta_hz * (TAU * phi_a).sin();
                    momentum = gamma_256 * momentum + (1.0 - gamma_256) * beta_hz * (TAU * phi_a).sin();
                    let p0 = phi_a;
                    phi_a += (480.0 + lorentz(momentum)) / fs_os;
                    let y = saw_mean(p0, phi_a);
                    phi_a = phi_a.rem_euclid(1.0);
                    y
                }
                3 => {
                    // Störmer–Verlet split per sub-tick (A half, B full, A half)
                    let depth_hz = depth() * 16_000.0 * prog;
                    let (a0, b0) = (phi_a, phi_b);
                    phi_a += 0.5 * (523.25 + depth_hz * (TAU * phi_b).sin()) / fs_os;
                    phi_b += (783.99 + 0.85 * depth_hz * (TAU * phi_a).sin()) / fs_os;
                    phi_a += 0.5 * (523.25 + depth_hz * (TAU * phi_b).sin()) / fs_os;
                    let y = 0.5 * (saw_mean(a0, phi_a) + saw_mean(b0, phi_b));
                    phi_a = phi_a.rem_euclid(1.0);
                    phi_b = phi_b.rem_euclid(1.0);
                    y
                }
                _ if is_ode(case_idx) => {
                    // forward Euler, point-sampled
                    let d = ode_rhs(case_idx, t_sec, t_sec, dur, &y);
                    for i in 0..4 {
                        y[i] += h * d[i];
                    }
                    let mut s = 0.0;
                    for &(c, sine, wgt) in ode_out(case_idx) {
                        s += wgt * if sine { sine_at(y[c]) } else { saw_at(y[c]) };
                    }
                    for i in 0..4 {
                        if ph[i] {
                            y[i] = y[i].rem_euclid(1.0);
                        }
                    }
                    s
                }
                0 | 13 => {
                    let p0 = phi_a;
                    acc_phase(&mut phi_a, &mut ca, adv(&|t: f64| mod_freq_hz_at_time(case_idx, t, dur).0, t_sec), boxed);
                    let y = saw_mean(p0, phi_a);
                    phi_a = phi_a.rem_euclid(1.0);
                    y
                }
                1 => {
                    let p0 = phi_a;
                    acc_phase(&mut phi_a, &mut ca, adv(&|t: f64| mod_freq_hz_at_time(1, t, dur).0, t_sec), boxed);
                    let y = sine_mean(p0, phi_a);
                    phi_a = phi_a.rem_euclid(1.0);
                    y
                }
                4 | 16 => {
                    // leader wraps (either direction) reset the follower to 0
                    let l0 = phi_b;
                    let mut l1 = l0;
                    acc_phase(&mut l1, &mut cb, adv(&|t: f64| lead_of(case_idx, t), t_sec), boxed);
                    let dp = adv(&|t: f64| mod_freq_hz_at_time(case_idx, t, dur).0, t_sec);
                    let y = if l1.floor() != l0.floor() && !boxed {
                        phi_a = 0.0;
                        -1.0
                    } else if l1.floor() != l0.floor() {
                        let target = if l1 > l0 { l1.floor() } else { l0.floor() };
                        let alpha = (target - l0) / (l1 - l0);
                        let before = saw_mean(phi_a, phi_a + alpha * dp);
                        let after = saw_mean(0.0, (1.0 - alpha) * dp);
                        phi_a = (1.0 - alpha) * dp;
                        alpha * before + (1.0 - alpha) * after
                    } else {
                        let p0 = phi_a;
                        acc_phase(&mut phi_a, &mut ca, dp, boxed);
                        let y = saw_mean(p0, phi_a);
                        phi_a = phi_a.rem_euclid(1.0);
                        y
                    };
                    phi_b = l1.rem_euclid(1.0);
                    y
                }
                5 | 14 => {
                    let (_, sym, _) = mod_freq_hz_at_time(case_idx, t_ctl, dur);
                    let p0 = phi_a;
                    acc_phase(&mut phi_a, &mut ca, adv(&|t: f64| mod_freq_hz_at_time(case_idx, t, dur).0, t_sec), boxed);
                    let w = |x: f64| {
                        let f = x - x.floor();
                        if f < sym { -1.0 + 2.0 * f / sym } else { 1.0 - 2.0 * (f - sym) / (1.0 - sym) }
                    };
                    let y = sample(&|x| antideriv::tri(x, sym), &w, p0, phi_a, boxed);
                    phi_a = phi_a.rem_euclid(1.0);
                    y
                }
                6 | 15 if boxed => {
                    // exact: pulse = 2·(frac(φ − d) − frac(φ)), width and PAM linear across
                    // the sub-tick, each piece between wraps integrated in closed form
                    let (_, d0, a0) = mod_freq_hz_at_time(case_idx, t_sec, dur);
                    let (_, d1, a1) = mod_freq_hz_at_time(case_idx, t_sec + h, dur);
                    let (a0, a1) = if case_idx == 6 { (a0, a1) } else { (1.0, 1.0) };
                    let p0 = phi_a;
                    acc_phase(&mut phi_a, &mut ca, adv(&|t: f64| mod_freq_hz_at_time(case_idx, t, dur).0, t_sec), boxed);
                    let y = 2.0 * (lin_frac_mean(p0 - d0, phi_a - d1, a0, a1) - lin_frac_mean(p0, phi_a, a0, a1));
                    phi_a = phi_a.rem_euclid(1.0);
                    if case_idx == 6 { y } else { y - (1.0 - (d0 + d1)) }
                }
                6 => {
                    let (_, duty, pam) = mod_freq_hz_at_time(6, t_ctl, dur);
                    let p0 = phi_a;
                    acc_phase(&mut phi_a, &mut ca, adv(&|t: f64| mod_freq_hz_at_time(6, t, dur).0, t_sec), boxed);
                    let w = |x: f64| if x - x.floor() < duty { 2.0 * (1.0 - duty) } else { -2.0 * duty };
                    let y = sample(&|x| antideriv::pulse(x, duty), &w, p0, phi_a, boxed);
                    phi_a = phi_a.rem_euclid(1.0);
                    y * pam
                }
                15 => {
                    // ±1 pulse: the DC-balanced levels shifted by −(1 − 2d)
                    let (_, duty, _) = mod_freq_hz_at_time(15, t_ctl, dur);
                    let p0 = phi_a;
                    acc_phase(&mut phi_a, &mut ca, adv(&|t: f64| mod_freq_hz_at_time(15, t, dur).0, t_sec), boxed);
                    let w = |x: f64| if x - x.floor() < duty { 2.0 * (1.0 - duty) } else { -2.0 * duty };
                    let y = sample(&|x| antideriv::pulse(x, duty), &w, p0, phi_a, boxed);
                    phi_a = phi_a.rem_euclid(1.0);
                    y - (1.0 - 2.0 * duty)
                }
                7 => {
                    let (_, drive, bias) = mod_freq_hz_at_time(7, t_sec + h, dur);
                    acc_phase(&mut phi_a, &mut ca, adv(&|t: f64| mod_freq_hz_at_time(7, t, dur).0, t_sec), boxed);
                    phi_a = phi_a.rem_euclid(1.0);
                    buchla259_fold_scalar(drive * (TAU * phi_a).sin() + bias)
                }
                // Static tones: phase from the exact rational f/fs = 2469 / (96000·os), so no
                // accumulator rounding drifts the pitch over 10^8 sub-ticks.
                8 => {
                    let p0 = exact_static_phase(n * os + sub, os);
                    saw_mean(p0, p0 + STATIC_SAW_HZ / fs_os)
                }
                9 => {
                    let p0 = exact_static_phase(n * os + sub, os);
                    sine_mean(p0, p0 + STATIC_SAW_HZ / fs_os)
                }
                _ => 0.0,
            };

            hist[wr] = sample_os;
            wr = (wr + 1) & (ring_len - 1);
        }

        // Decimate os x -> 1x via the symmetric FIR dot product
        let latest = (wr + ring_len - 1) & (ring_len - 1);
        let n_taps = fir.len();
        let center = (n_taps - 1) / 2;
        let mut acc = [0.0_f64; 4];
        for k in 0..center {
            let s1 = hist[(latest + ring_len - k) & (ring_len - 1)];
            let s2 = hist[(latest + ring_len - (n_taps - 1 - k)) & (ring_len - 1)];
            acc[k % 4] = fir[k].mul_add(s1 + s2, acc[k % 4]);
        }
        let acc = fir[center].mul_add(hist[(latest + ring_len - center) & (ring_len - 1)], (acc[0] + acc[1]) + (acc[2] + acc[3]));
        out.push(0.85 * acc);
    }
    out
}

/// `x += inc` with Kahan compensation `c` (accurate references), or plain (naive).
fn kahan_add(x: &mut f64, c: &mut f64, inc: f64) {
    let yv = inc - *c;
    let t = *x + yv;
    *c = (t - *x) - yv;
    *x = t;
}

fn acc_phase(x: &mut f64, c: &mut f64, inc: f64, boxed: bool) {
    if boxed { kahan_add(x, c, inc) } else { *x += inc }
}

/// `frac(STATIC_SAW_HZ · tick / fs_os)` computed exactly (1234.5 Hz = 2469/2 Hz).
fn exact_static_phase(tick: usize, os: usize) -> f64 {
    const _: () = assert!(STATIC_SAW_HZ == 1234.5);
    let den = 96_000 * os as u128;
    ((2469 * tick as u128) % den) as f64 / den as f64
}

/// Writes zero-dependency 32-bit IEEE Float RIFF WAV (`format_tag = 3`) so DAWs & analyzers read full dynamic range.
fn write_wav_f32(path: &Path, samples: &[f64], sample_rate: u32) -> std::io::Result<()> {
    let mut f = BufWriter::new(File::create(path)?);
    let data_bytes = (samples.len() * 4) as u32;
    let riff_size = 36 + data_bytes;

    f.write_all(b"RIFF")?;
    f.write_all(&riff_size.to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16_u32.to_le_bytes())?;
    f.write_all(&3_u16.to_le_bytes())?; // 3 = IEEE 32-bit float
    f.write_all(&1_u16.to_le_bytes())?; // 1 channel (Mono)
    f.write_all(&sample_rate.to_le_bytes())?;
    f.write_all(&(sample_rate * 4).to_le_bytes())?;
    f.write_all(&4_u16.to_le_bytes())?;
    f.write_all(&32_u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_bytes.to_le_bytes())?;

    for &s in samples {
        f.write_all(&(s as f32).to_le_bytes())?;
    }
    f.flush()
}

fn peak(sig: &[f64]) -> f64 {
    sig.iter().fold(0.0_f64, |m, x| m.max(x.abs()))
}


/// Zero-phase amplitude response of the (symmetric) 256x reference decimator at the
/// 48 kHz FFT bins `k * 48000 / nfft`, `k < nfft/2`.
fn ref_fir_gain(fir: &[f64], os: usize, nfft: usize) -> Vec<f64> {
    let fs_os = FS_BASE * os as f64;
    let c = (fir.len() - 1) / 2;
    let k_max = (BAND_HZ.1 * nfft as f64 / FS_BASE) as usize + 2;
    let mut g = vec![1.0; nfft / 2];
    // Σ_j 2 h[c + j] cos(jw): the rotation e^{ijw} advanced by complex multiplication and
    // re-anchored with an exact sin/cos every 256 taps (error ~1e-14, far below what the
    // −200 dB comparison needs, at 1/256 of the trigonometric calls)
    g.iter_mut().enumerate().take(k_max).for_each(|(k, gk)| {
        let w = TAU * (k as f64 * FS_BASE / nfft as f64) / fs_os;
        let (sw, cw) = w.sin_cos();
        let mut s = fir[c];
        let (mut zr, mut zi) = (1.0_f64, 0.0_f64);
        for j in 1..=c {
            if j % 256 == 0 {
                let (si, co) = (w * j as f64).sin_cos();
                zr = co;
                zi = si;
            } else {
                let nr = zr * cw - zi * sw;
                zi = zr * sw + zi * cw;
                zr = nr;
            }
            s += 2.0 * fir[c + j] * zr;
        }
        *gk = s;
    });
    g
}

struct Comparison {
    /// Fractional delay (48 kHz samples) applied to `a` to match `b`.
    delay: f64,
    snr_full_db: f64,
    snr_first_db: f64,
    /// `a` shifted by `delay`, band-limited to `BAND_HZ`.
    a_aligned: Vec<f64>,
    /// In-band residual `a_aligned - b` (reference droop removed).
    residual: Vec<f64>,
}

/// Aligns `a` to `b` with the fractional delay (and, unless `exact_gain`, a least-squares real
/// gain) minimising their difference in `BAND_HZ`, then measures the residual.
fn compare(a: &[f64], a_gain: &[f64], b: &[f64], ref_gain: &[f64], nfft: usize, exact_gain: bool) -> Comparison {
    // Two passes: the end tapers are applied before the fractional shift, so a large shift
    // misaligns `a`'s tapers against `b`'s and biases the band-wide fit. Shift `a` by the
    // whole-sample part of the first estimate, re-taper, then fit the remainder.
    let first = compare_once(a, a_gain, b, ref_gain, nfft, exact_gain, 0.0);
    let k = first.delay.round() as isize;
    let n = a.len() as isize;
    let shifted: Vec<f64> = (0..n).map(|i| {
        let j = i + k; // a_aligned(t) = a(t + delay)
        if (0..n).contains(&j) { a[j as usize] } else { 0.0 }
    }).collect();
    let second = compare_once(&shifted, a_gain, b, ref_gain, nfft, exact_gain, 0.0);
    // third pass: taper `a` where it will land after the fractional shift
    let mut c = compare_once(&shifted, a_gain, b, ref_gain, nfft, exact_gain, second.delay);
    c.delay += k as f64;
    c
}

fn compare_once(a: &[f64], a_gain: &[f64], b: &[f64], ref_gain: &[f64], nfft: usize, exact_gain: bool, taper_shift: f64) -> Comparison {
    let n = a.len().min(b.len());
    // Smooth (raised-cosine) tapers at both ends: a hard start/stop, shifted by a fractional
    // delay and then band-limited, rings far into the signal and caps the measurable SNR
    // near 80 dB. The measurement windows below lie where both tapers are exactly 1.
    const TAPER: usize = 6000;
    // `shift`: evaluate the taper at `i + shift`, so that after `a` is advanced by `shift`
    // its taper coincides with `b`'s.
    let spec = |x: &[f64], shift: f64| {
        let mut re = vec![0.0; nfft];
        let mut im = vec![0.0; nfft];
        for i in 0..n {
            let p = i as f64 + shift;
            // zero over the first/last 256 samples: the engines' start-up transients differ
            let e = (p.min((n - 1) as f64 - p) - 256.0).max(0.0);
            let w = if e >= TAPER as f64 { 1.0 } else { 0.5 - 0.5 * (std::f64::consts::PI * e / TAPER as f64).cos() };
            re[i] = x[i] * w;
        }
        fft(&mut re, &mut im, false);
        (re, im)
    };
    let (mut ar, mut ai) = spec(a, taper_shift);
    for k in 0..nfft / 2 {
        ar[k] /= a_gain[k];
        ai[k] /= a_gain[k];
    }
    let (br, bi) = spec(b, 0.0);
    let k_lo = (BAND_HZ.0 * nfft as f64 / FS_BASE).ceil() as usize;
    let k_hi = (BAND_HZ.1 * nfft as f64 / FS_BASE) as usize;
    // reference with its decimator droop divided out
    let bc: Vec<(f64, f64)> = (0..=k_hi).map(|k| (br[k] / ref_gain[k], bi[k] / ref_gain[k])).collect();

    // cost(τ) = Σ |A e^{iωτ} − B|² over the band; maximise Re Σ A e^{iωτ} B*.
    let corr = |tau: f64| {
        let mut s = 0.0;
        for k in k_lo..=k_hi {
            let w = TAU * k as f64 / nfft as f64 * tau;
            let (c, si) = (w.cos(), w.sin());
            let (xr, xi) = (ar[k] * c - ai[k] * si, ar[k] * si + ai[k] * c);
            s += xr * bc[k].0 + xi * bc[k].1;
        }
        s
    };
    // quarter-sample coarse grid: a whole-sample grid can miss a half-integer delay of a
    // signal with strong content near the band edge and lock onto a modulation period away
    let mut best = (f64::MIN, 0.0);
    for q in -320..=320 {
        let lag = q as f64 * 0.25;
        let c = corr(lag);
        if c > best.0 {
            best = (c, lag);
        }
    }
    let (mut lo, mut hi) = (best.1 - 0.25, best.1 + 0.25);
    for _ in 0..60 {
        let m1 = lo + (hi - lo) / 3.0;
        let m2 = hi - (hi - lo) / 3.0;
        if corr(m1) < corr(m2) { lo = m1 } else { hi = m2 }
    }
    let mut tau = 0.5 * (lo + hi);
    // The peak of corr is flat (quadratic), so comparing values there resolves τ only to
    // about √ε (a phase error near 1e-6 rad, a false −125 dB floor). Polish τ on the root of
    // the derivative, which crosses zero linearly: corr'(τ) = −Im Σ ω_k A_k e^{iω_kτ} B_k*.
    let dcorr = |tau: f64| {
        let mut s = 0.0;
        for k in k_lo..=k_hi {
            let wk = TAU * k as f64 / nfft as f64;
            let (c, si) = ((wk * tau).cos(), (wk * tau).sin());
            let (xr, xi) = (ar[k] * c - ai[k] * si, ar[k] * si + ai[k] * c);
            s -= wk * (xi * bc[k].0 - xr * bc[k].1);
        }
        s
    };
    let (mut a0, mut a1) = (tau - 1e-3, tau + 1e-3);
    let (d0, d1) = (dcorr(a0), dcorr(a1));
    if d0 > 0.0 && d1 < 0.0 {
        for _ in 0..80 {
            let m = 0.5 * (a0 + a1);
            if dcorr(m) > 0.0 { a0 = m } else { a1 = m }
        }
        tau = 0.5 * (a0 + a1);
    }

    // aligned, band-limited spectra -> time domain
    let mut xr = vec![0.0; nfft];
    let mut xi = vec![0.0; nfft];
    let mut yr = vec![0.0; nfft];
    let mut yi = vec![0.0; nfft];
    for k in k_lo..=k_hi {
        let w = TAU * k as f64 / nfft as f64 * tau;
        let (c, si) = (w.cos(), w.sin());
        xr[k] = ar[k] * c - ai[k] * si;
        xi[k] = ar[k] * si + ai[k] * c;
        yr[k] = bc[k].0;
        yi[k] = bc[k].1;
        // Hermitian mirror for a real signal
        xr[nfft - k] = xr[k];
        xi[nfft - k] = -xi[k];
        yr[nfft - k] = yr[k];
        yi[nfft - k] = -yi[k];
    }
    fft(&mut xr, &mut xi, true);
    fft(&mut yr, &mut yi, true);
    let mut a_al: Vec<f64> = xr[..n].to_vec();
    let b_bl: Vec<f64> = yr[..n].to_vec();

    if !exact_gain {
        // least-squares gain on the interior (for engines with their own output scale)
        let (s0, s1) = (8192, n - 8192);
        let num: f64 = (s0..s1).map(|i| a_al[i] * b_bl[i]).sum();
        let den: f64 = (s0..s1).map(|i| a_al[i] * a_al[i]).sum();
        let g = if den > 0.0 { num / den } else { 1.0 };
        a_al.iter_mut().for_each(|v| *v *= g);
    }
    let residual: Vec<f64> = a_al.iter().zip(&b_bl).map(|(x, y)| x - y).collect();
    let snr = |s0: usize, s1: usize| {
        let pe: f64 = residual[s0..s1].iter().map(|x| x * x).sum();
        let pb: f64 = b_bl[s0..s1].iter().map(|x| x * x).sum();
        10.0 * (pb / pe.max(1e-300)).log10()
    };
    // interior only: the brick-wall band limit rings near the start and end of the render
    Comparison {
        delay: tau,
        snr_full_db: snr(8192, n - 8192),
        snr_first_db: snr(8192, 8192 + 9600),
        a_aligned: a_al,
        residual,
    }
}

/// In-place iterative radix-2 complex FFT (`inverse` scales by 1/n).
fn fft(re: &mut [f64], im: &mut [f64], inverse: bool) {
    let n = re.len();
    let mut j = 0_usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2_usize;
    while len <= n {
        let half = len >> 1;
        for k in 0..half {
            // exact twiddles (no recurrence drift) for a clean -150 dB floor
            let ang = sign * TAU * k as f64 / len as f64;
            let (wr, wi) = (ang.cos(), ang.sin());
            for start in (0..n).step_by(len) {
                let (p, q) = (start + k, start + k + half);
                let v_r = re[q] * wr - im[q] * wi;
                let v_i = re[q] * wi + im[q] * wr;
                re[q] = re[p] - v_r;
                im[q] = im[p] - v_i;
                re[p] += v_r;
                im[p] += v_i;
            }
        }
        len <<= 1;
    }
    if inverse {
        let s = 1.0 / n as f64;
        re.iter_mut().for_each(|x| *x *= s);
        im.iter_mut().for_each(|x| *x *= s);
    }
}

/// Cases with an analytic law and a piecewise-polynomial waveform, where BLEP applies.
fn has_blep(idx: usize) -> bool {
    matches!(idx, 0 | 4 | 5 | 6 | 8 | 13 | 14 | 15 | 16)
}

/// The case rendered at 2x by a BLEP method (see `blep.rs`), decimated by v3's halfband.
fn render_blep_case(idx: usize, n_samples: usize, b: &blep::Blep, filt: &V3Filter) -> Vec<f64> {
    let h = 1.0 / FS_2X;
    let dur = n_samples as f64 / FS_BASE;
    let m_total = 2 * n_samples;
    let simpson = |f: &dyn Fn(f64) -> f64, t: f64| (f(t) + 4.0 * f(t + 0.5 * h) + f(t + h)) * h / 6.0;
    // phase advance over the first half of the sample (for the mid-sample phase)
    let half = |f: &dyn Fn(f64) -> f64, t: f64| (f(t) + 4.0 * f(t + 0.25 * h) + f(t + 0.5 * h)) * h / 12.0;
    let mut x = vec![0.0; m_total];
    let (mut p, mut pc) = (0.0_f64, 0.0_f64);
    let (mut l, mut lc) = (0.0_f64, 0.0_f64);
    let saw_w = |q: f64| saw_at(q);
    let saw_dw = |_: f64| 2.0;
    let saw = blep::Wave { w: &saw_w, dw: &saw_dw, levels: &[0.0] };
    for m in 1..m_total {
        let t0 = (m - 1) as f64 * h;
        let t1 = m as f64 * h;
        let law = |t: f64| mod_freq_hz_at_time(idx, t, dur).0;
        let p0 = p;
        match idx {
            4 | 16 => {
                let lead = |t: f64| lead_of(idx, t);
                let l0 = l;
                let lm = l0 + half(&lead, t0);
                acc_phase(&mut l, &mut lc, simpson(&lead, t0), true);
                let dpf = simpson(&law, t0);
                // the quadratic through (0, q0), (½, qm), (1, q1): the same phase model as the
                // other branches, so that the event time and the reset phase are second-order
                let quad = |q0: f64, qm: f64, q1: f64, u: f64| q0 + u * (-3.0 * q0 + 4.0 * qm - q1) + u * u * (2.0 * q0 - 4.0 * qm + 2.0 * q1);
                if l.floor() != l0.floor() {
                    let target = if l > l0 { l.floor() } else { l0.floor() };
                    // the leader crossing on the leader's quadratic (Newton from the chord)
                    let mut alpha = (target - l0) / (l - l0);
                    for _ in 0..4 {
                        let gv = quad(l0, lm, l, alpha) - target;
                        let dg = (-3.0 * l0 + 4.0 * lm - l) + 2.0 * alpha * (2.0 * l0 - 4.0 * lm + 2.0 * l);
                        if dg != 0.0 {
                            alpha = (alpha - gv / dg).clamp(0.0, 1.0);
                        }
                    }
                    let (pm_full, p1_full) = (p0 + half(&law, t0), p0 + dpf);
                    let fq = |u: f64| quad(p0, pm_full, p1_full, u);
                    let pa = fq(alpha);
                    blep::correct_segment(b, &mut x, m, 0.0, alpha, p0, fq(0.5 * alpha), pa, &saw, 1.0);
                    // the reset: from saw(pa) to −1, same slope on both sides
                    let before = saw_at(pa - 1e-12 * dpf.signum());
                    b.add(&mut x, m, alpha, -1.0 - before, 0.0);
                    let pb = p1_full - pa;
                    blep::correct_segment(b, &mut x, m, alpha, 1.0 - alpha, 0.0, fq(0.5 * (1.0 + alpha)) - pa, pb, &saw, 1.0);
                    p = pb;
                    pc = 0.0;
                } else {
                    acc_phase(&mut p, &mut pc, dpf, true);
                    let pm = p0 + half(&law, t0);
                    blep::correct_segment(b, &mut x, m, 0.0, 1.0, p0, pm, p, &saw, 1.0);
                }
                x[m] += saw_at(p);
                l = l.rem_euclid(1.0);
            }
            5 | 14 => {
                acc_phase(&mut p, &mut pc, simpson(&law, t0), true);
                let s = mod_freq_hz_at_time(idx, t1, dur).1;
                let w = move |q: f64| {
                    let f = q - q.floor();
                    if f < s { -1.0 + 2.0 * f / s } else { 1.0 - 2.0 * (f - s) / (1.0 - s) }
                };
                let dw = move |q: f64| if q - q.floor() < s { 2.0 / s } else { -2.0 / (1.0 - s) };
                let lv = [0.0, s];
                blep::correct_segment(b, &mut x, m, 0.0, 1.0, p0, p0 + half(&law, t0), p, &blep::Wave { w: &w, dw: &dw, levels: &lv }, 1.0);
                x[m] += w(p);
            }
            6 | 15 => {
                acc_phase(&mut p, &mut pc, simpson(&law, t0), true);
                let pm = p0 + half(&law, t0);
                let ctl = |t: f64| mod_freq_hz_at_time(idx, t, dur);
                let (d0, dm, d1) = (ctl(t0).1, ctl(t0 + 0.5 * h).1, ctl(t1).1);
                let pam_m = ctl(t0 + 0.5 * h).2;
                // the wrap (φ crosses an integer): the pulse jumps up by 2
                let up = |q: f64| -saw_at(q);
                let flat0 = |_: f64| 0.0;
                blep::correct_segment(b, &mut x, m, 0.0, 1.0, p0, pm, p, &blep::Wave { w: &up, dw: &flat0, levels: &[0.0] }, pam_m);
                // the moving edge (φ − d(t) crosses an integer): the pulse jumps down by 2
                let down = |q: f64| saw_at(q);
                blep::correct_segment(b, &mut x, m, 0.0, 1.0, p0 - d0, pm - dm, p - d1, &blep::Wave { w: &down, dw: &flat0, levels: &[0.0] }, pam_m);
                let (_, d, pam) = ctl(t1);
                let f = p - p.floor();
                // case 16 is the ±1 pulse: the balanced levels shifted by −(1 − 2d)
                x[m] += pam * if f < d { 2.0 * (1.0 - d) } else { -2.0 * d } - if idx == 15 { 1.0 - 2.0 * d } else { 0.0 };
            }
            _ => {
                acc_phase(&mut p, &mut pc, simpson(&law, t0), true);
                blep::correct_segment(b, &mut x, m, 0.0, 1.0, p0, p0 + half(&law, t0), p, &saw, 1.0);
                x[m] += saw_at(p);
            }
        }
        // keep the phase small; the BLEP crossings were taken on the unwrapped values
        let k = p.floor();
        if k != 0.0 && idx != 4 && idx != 16 {
            p -= k;
        }
    }
    decimate_like_v3(&x, filt, n_samples)
}

/// v3's halfband decimation of a 2x signal, delayed by v3's ring centre (16 ticks) so that
/// every engine shares one latency and the delay fit compares like with like, at the common
/// output scale.
fn decimate_like_v3(x: &[f64], filt: &V3Filter, n_samples: usize) -> Vec<f64> {
    let hb = &filt.hb;
    (0..n_samples)
        .map(|k| {
            let c = (2 * k).wrapping_sub(16);
            if c >= x.len() {
                return 0.0;
            }
            0.85 * hb.iter().enumerate().map(|(i, hv)| if c >= i { hv * x[c - i] } else { 0.0 }).sum::<f64>()
        })
        .collect()
}
