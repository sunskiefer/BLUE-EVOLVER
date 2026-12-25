//! The cases rendered by the four-voice engine ([`cb_spmp_handover::bank`]).
//!
//! One voice of the group plays the case from its start, and that is the one that is scored. Its three
//! neighbours play the same case from later on, so that every lane has events, breakpoints and split levels
//! of its own.

use super::*;
use cb_spmp_handover::bank::{self, Clock, Control, Coupled, Each, Law, Network, Piece, Shape, Span, Stream};
use cb_spmp_handover::lanes::{Four, Simd};

/// The voice that is scored.
const SCORED: usize = 2;
/// How many ticks ahead each voice is.
const AHEAD: Four = [48_000.0, 9_601.0, 0.0, 100_003.0];

/// A network case, for the spans of one tick.
struct Case<'a> {
    idx: usize,
    duration: f64,
    start: f64,
    spans: &'a [Span],
}

impl<const N: usize> Network<N> for Case<'_> {
    /// Time and the middle of the span that it is in, which says which control segment applies.
    type Controls<S: Simd> = (Four, Four);

    fn controls<S: Simd>(&self, time: S) -> (Four, Four) {
        let time = time.to_array();
        let middle = std::array::from_fn(|v| {
            let u = time[v] - self.start;
            let inside = |s: &&Span| s.length[v] > 0.0 && u >= s.start[v] && u < s.start[v] + s.length[v];
            let last = self.spans.iter().rev().find(|s| s.length[v] > 0.0).expect("every voice has a span");
            let span = self.spans.iter().find(inside).unwrap_or(last);
            self.start + span.start[v] + 0.5 * span.length[v]
        });
        (time, middle)
    }

    fn slopes<S: Simd>(&self, (time, middle): &(Four, Four), y: &[S; N]) -> [S; N] {
        let y = y.map(S::to_array);
        let mut out = [[0.0; 4]; N];
        for v in 0..4 {
            let own = y.map(|y| y[v]);
            let at = |t: f64| (t + AHEAD[v]) / FS_2X;
            let slopes = ode_rhs(self.idx, at(time[v]), at(middle[v]), self.duration, &own);
            for (out, slope) in out.iter_mut().zip(slopes) {
                out[v] = slope / FS_2X;
            }
        }
        out.map(S::new)
    }
}

/// One tick of a network with `N` variables, mixed as the case asks for.
fn network_tick<const N: usize>(
    group: &mut Coupled<N>,
    case: &Case,
    pieces: &mut Vec<[Piece; N]>,
) -> bank::Moments {
    group.tick(case.start, case.spans, case, pieces);
    let mut mix = [[0.0; 4]; MOMENTS];
    for &(variable, sine, weight) in ode_out(case.idx) {
        let shape = if sine { Shape::Sine } else { Shape::Saw };
        let moments = bank::project(pieces.iter().map(|p| &p[variable]), &shape);
        for (mix, own) in mix.iter_mut().zip(moments) {
            for (mix, own) in mix.iter_mut().zip(own) {
                *mix = weight.mul_add(own, *mix);
            }
        }
    }
    mix
}

/// [`render_v3_case`] by the four-voice engine.
pub fn render_case(idx: usize, n_samples: usize, filter: &V3Filter) -> Vec<f64> {
    let duration = n_samples as f64 / FS_BASE;
    let seconds = |v: usize, t: f64| (t + AHEAD[v]) / FS_2X;
    let main = Each(|v, t| mod_freq_hz_at_time(idx, seconds(v, t), duration).0 / FS_2X);
    let lead = Each(|v, t| lead_of(idx, seconds(v, t)) / FS_2X);
    let first = Each(|v, t| mod_freq_hz_at_time(idx, seconds(v, t), duration).1);
    let second = Each(|v, t| mod_freq_hz_at_time(idx, seconds(v, t), duration).2);
    let tick = [Span::TICK];
    // every phase is 0 at t = 0, one tick in
    let mut pieces = Vec::with_capacity(8);
    let mut leader = Vec::with_capacity(4);
    let mut clock = begin(&main, &mut pieces);
    let mut lead_clock = begin(&lead, &mut leader);
    let phases = ode_phases(idx);
    let mut two = Coupled::<2>::new([[0.0; 4]; 2], [phases[0], phases[1]]);
    let mut three = Coupled::<3>::new([[0.0; 4]; 3], [true; 3]);
    let mut four = Coupled::<4>::new([[0.0; 4]; 4], [true; 4]);
    let (mut two_out, mut three_out, mut four_out) = (Vec::new(), Vec::new(), Vec::new());
    let (mut hits, mut cut, mut spans, mut found) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut stream = Stream::default();
    let mut out = Vec::with_capacity(n_samples);
    for j in 0..2 * n_samples {
        let start = j as f64 - 1.0;
        let moments = if is_ode(idx) {
            if start < 0.0 {
                [[0.0; 4]; MOMENTS]
            } else {
                let breaks: [Vec<f64>; 4] = std::array::from_fn(|v| {
                    found.clear();
                    breaks(idx, seconds(v, start), seconds(v, start + 1.0), &mut found);
                    found.iter().map(|b| b * FS_2X - AHEAD[v] - start).collect()
                });
                bank::spans(2, breaks.each_ref().map(Vec::as_slice), &mut spans);
                let case = Case { idx, duration, start, spans: &spans };
                match idx {
                    2 | 3 | 12 => network_tick(&mut two, &case, &mut two_out),
                    11 => network_tick(&mut three, &case, &mut three_out),
                    _ => network_tick(&mut four, &case, &mut four_out),
                }
            }
        } else {
            clock.tick(start, &tick, &main, &mut pieces);
            let shape = match idx {
                1 | 9 => Shape::Sine,
                5 | 14 => Shape::Triangle { symmetry: Control::follow(start, &first) },
                6 | 15 => Shape::Pulse {
                    duty: Control::follow(start, &first),
                    level: Control::follow(start, &second),
                    balanced: idx == 6,
                },
                7 => {
                    let drive =
                        |t: f64| std::array::from_fn(|v| mod_freq_hz_at_time(7, seconds(v, t), duration).1);
                    Shape::Folder { drive: [drive(start), drive(start + 1.0)], bias: [0.18; 4] }
                }
                _ => Shape::Saw,
            };
            if matches!(idx, 4 | 16) {
                lead_clock.tick(start, &tick, &lead, &mut leader);
                bank::resets(&leader, [0.0; 4], TzSyncMode::Bidirectional, &mut hits);
                clock.reset(&pieces, &hits, &mut cut);
                std::mem::swap(&mut pieces, &mut cut);
            }
            bank::project(&pieces, &shape)
        };
        if let Some(voices) = stream.push(filter, &moments) {
            out.push(0.85 * voices[SCORED]);
        }
    }
    let recoveries = [two.recoveries, three.recoveries, four.recoveries].concat().iter().sum::<u64>();
    if recoveries > 0 {
        eprintln!("  case {}: {recoveries} recoveries in the four-voice engine", idx + 1);
    }
    out
}

/// Clocks one tick before `t = 0`, where every phase is 0.
fn begin<L: Law>(law: &L, pieces: &mut Vec<Piece>) -> Clock {
    let mut clock = Clock::default();
    clock.tick(-1.0, &[Span::TICK], law, pieces);
    let piece = &pieces[0];
    Clock::new(std::array::from_fn(|v| -piece.c[1..].iter().rev().map(|c| c[v]).sum::<f64>()))
}
