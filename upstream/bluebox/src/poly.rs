//! Polyphonic voice allocator and click-free voice-stealing crossfade envelope.
//!
//! Each voice in Bluebox's polyphonic mode is a complete independent emulated board.
//! [`PolyRouter`] assigns incoming MIDI Note On/Off messages across `N` voices (`1`, `4`,
//! or `8`), manages sustain pedal (`CC 64`) and All Notes/Sound Off (`CC 120`/`123`), and
//! broadcasts global controllers, pitch bend, aftertouch, clock, and `SysEx` to every voice.
//!
//! When a live voice must be stolen, [`PolyRouter`] schedules a raised-cosine anti-click
//! fade-out ([`StealEnvelope`]) before delaying the replacement Note On until the old
//! voice has smoothly reached zero, holds silence across the UART + PIC retrigger window,
//! and smoothly fades the new note in.

use std::f32::consts::PI;

use crate::engine::MidiEvent;

/// Raised-cosine fade-out duration before a stolen voice is retriggered (2.67 ms at 48 kHz).
pub const STEAL_FADE_OUT: u32 = 128;
/// Silent floor held after the delayed Note On while UART clocks in and PIC retriggers (2.33 ms).
pub const STEAL_MUTE_HOLD: u32 = 112;
/// Raised-cosine fade-in duration as the newly stolen note emerges (2.0 ms at 48 kHz).
pub const STEAL_FADE_IN: u32 = 96;

/// RMS threshold (~−72 dBFS) below which a releasing voice is considered silent.
pub const SILENCE_RMS: f32 = 2.5e-4;
/// Consecutive quiet chunks (~42 ms at 128 samples / 48 kHz) before a releasing voice
/// transitions automatically to [`VoiceState::Free`].
const QUIET_CHUNKS_TO_FREE: u16 = 16;
/// Consecutive quiet chunks (~170 ms at 128 samples / 48 kHz) while [`VoiceState::Free`]
/// before an idle polyphonic voice may enter sleep mode.
pub const SLEEP_QUIET_CHUNKS: u16 = 64;

/// Allocation state of a single synth voice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceState {
    /// Silent and idle; stealing this voice adds zero latency and no crossfade.
    Free,
    /// Received Note Off and decaying through its release tail.
    Releasing,
    /// Key lifted while sustain pedal (`CC 64`) is held.
    Sustained,
    /// Physically held by an active Note On.
    Held,
}

/// One MIDI message routed to a specific voice slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoutedMidi {
    /// Target voice index (`0..voices`).
    pub voice: usize,
    /// Codec-sample timestamp at which the board should receive the bytes.
    pub stamp: u64,
    /// Raw MIDI bytes.
    pub data: [u8; 3],
    /// Number of valid bytes in `data` (`1..=3`).
    pub len: u8,
    /// When `Some(t)`, triggers an anti-click voice-stealing envelope at codec sample `t`
    /// and supersedes any earlier unsent Note On queued for this voice.
    pub steal_fade_at: Option<u64>,
}

#[derive(Debug, Clone, Copy)]
struct VoiceAlloc {
    state: VoiceState,
    note: Option<u8>,
    channel: u8,
    note_on_seq: u64,
    release_seq: u64,
    last_note_on_stamp: u64,
    rms: f32,
    quiet_chunks: u16,
    free_quiet_chunks: u16,
    /// True if the backing voice worker panicked and was taken offline.
    dead: bool,
}

impl Default for VoiceAlloc {
    fn default() -> Self {
        Self {
            state: VoiceState::Free,
            note: None,
            channel: 0,
            note_on_seq: 0,
            release_seq: 0,
            last_note_on_stamp: 0,
            rms: 0.0,
            quiet_chunks: 0,
            free_quiet_chunks: 0,
            dead: false,
        }
    }
}

/// Polyphonic MIDI voice allocator across `N` full synth boards.
#[derive(Debug, Clone)]
pub struct PolyRouter {
    voices: Vec<VoiceAlloc>,
    sustain: bool,
    seq: u64,
}

impl PolyRouter {
    /// Creates a router managing `voice_count` voices (clamped to at least 1).
    #[must_use]
    pub fn new(voice_count: usize) -> Self {
        Self {
            voices: vec![VoiceAlloc::default(); voice_count.max(1)],
            sustain: false,
            seq: 0,
        }
    }

    /// Number of managed voices.
    #[must_use]
    pub fn len(&self) -> usize {
        self.voices.len()
    }

    /// Whether the router has no voices (always false; at least 1 voice exists).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.voices.is_empty()
    }

    /// Resets all voices to [`VoiceState::Free`] and clears sustain state.
    pub fn reset(&mut self) {
        for v in &mut self.voices {
            *v = VoiceAlloc::default();
        }
        self.sustain = false;
        self.seq = 0;
    }

    /// Marks voices whose backing worker threads died so future notes avoid them.
    pub fn sync_dead(&mut self, dead_mask: u16) {
        for (i, v) in self.voices.iter_mut().enumerate() {
            let is_dead = i < 16 && (dead_mask & (1u16 << i)) != 0;
            if is_dead && !v.dead {
                v.dead = true;
                v.state = VoiceState::Free;
                v.note = None;
                v.rms = 0.0;
                v.quiet_chunks = 0;
                v.free_quiet_chunks = 0;
            }
        }
    }

    /// Updates each voice's smoothed output RMS so releasing voices that have decayed to
    /// silence become [`VoiceState::Free`], sustained-silent [`VoiceState::Free`] voices
    /// become eligible to sleep, and voice stealing prefers the quietest tail.
    pub fn update_rms(&mut self, rms_per_voice: &[f32]) {
        for (alloc, &rms) in self.voices.iter_mut().zip(rms_per_voice) {
            if alloc.dead {
                alloc.rms = 0.0;
                alloc.free_quiet_chunks = 0;
                continue;
            }
            alloc.rms = rms;
            match alloc.state {
                VoiceState::Releasing => {
                    alloc.free_quiet_chunks = 0;
                    if rms < SILENCE_RMS {
                        alloc.quiet_chunks = alloc.quiet_chunks.saturating_add(1);
                        if alloc.quiet_chunks >= QUIET_CHUNKS_TO_FREE {
                            alloc.state = VoiceState::Free;
                            alloc.note = None;
                            alloc.quiet_chunks = 0;
                        }
                    } else {
                        alloc.quiet_chunks = 0;
                    }
                }
                VoiceState::Free => {
                    if rms < SILENCE_RMS {
                        alloc.free_quiet_chunks = alloc.free_quiet_chunks.saturating_add(1);
                    } else {
                        alloc.free_quiet_chunks = 0;
                    }
                }
                VoiceState::Held | VoiceState::Sustained => {
                    alloc.free_quiet_chunks = 0;
                }
            }
        }
    }

    /// Whether `voice` has been [`VoiceState::Free`] and silent for at least
    /// [`SLEEP_QUIET_CHUNKS`] consecutive chunks and can safely be put to sleep.
    #[must_use]
    pub fn is_sleepable(&self, voice: usize) -> bool {
        self.voices.get(voice).is_some_and(|v| {
            !v.dead && v.state == VoiceState::Free && v.free_quiet_chunks >= SLEEP_QUIET_CHUNKS
        })
    }

    /// Resets `voice`'s idle-silence counter so it stays awake.
    pub fn wake_voice(&mut self, voice: usize) {
        if let Some(v) = self.voices.get_mut(voice) {
            v.free_quiet_chunks = 0;
        }
    }

    fn next_seq(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    /// Routes one stamped MIDI message into `out`.
    pub fn route(&mut self, ev: MidiEvent, out: &mut Vec<RoutedMidi>) {
        if ev.len == 0 {
            return;
        }
        if self.voices.len() == 1 {
            out.push(RoutedMidi {
                voice: 0,
                stamp: ev.stamp,
                data: ev.data,
                len: ev.len,
                steal_fade_at: None,
            });
            return;
        }

        let status_byte = ev.data[0];
        if status_byte >= 0xF0 {
            self.broadcast(ev, out);
            return;
        }

        let status = status_byte & 0xF0;
        let ch = status_byte & 0x0F;
        match status {
            0x90 if ev.len >= 3 && ev.data[2] > 0 => {
                self.route_note_on(ev.stamp, ch, ev.data[1] & 0x7F, ev.data[2] & 0x7F, out);
            }
            0x80 | 0x90 if ev.len >= 2 => {
                let vel = if status == 0x80 && ev.len >= 3 {
                    ev.data[2] & 0x7F
                } else {
                    0
                };
                self.route_note_off(ev.stamp, ch, ev.data[1] & 0x7F, vel, out);
            }
            0xB0 if ev.len >= 3 => {
                let cc = ev.data[1] & 0x7F;
                let val = ev.data[2] & 0x7F;
                match cc {
                    64 => self.route_sustain(ev.stamp, val >= 64, out),
                    120 | 123 => self.route_all_notes_off(ev, out),
                    _ => self.broadcast(ev, out),
                }
            }
            0xA0 if ev.len >= 3 => {
                let note = ev.data[1] & 0x7F;
                let mut matched = false;
                for (i, v) in self.voices.iter().enumerate() {
                    if v.note == Some(note) && v.state != VoiceState::Free {
                        out.push(RoutedMidi {
                            voice: i,
                            stamp: ev.stamp,
                            data: ev.data,
                            len: ev.len,
                            steal_fade_at: None,
                        });
                        matched = true;
                    }
                }
                if !matched {
                    self.broadcast(ev, out);
                }
            }
            _ => self.broadcast(ev, out),
        }
    }

    fn broadcast(&self, ev: MidiEvent, out: &mut Vec<RoutedMidi>) {
        for (voice, v) in self.voices.iter().enumerate() {
            if v.dead {
                continue;
            }
            out.push(RoutedMidi {
                voice,
                stamp: ev.stamp,
                data: ev.data,
                len: ev.len,
                steal_fade_at: None,
            });
        }
    }

    fn pick_voice(&self, note: u8) -> (usize, bool) {
        // 1. Retrigger same note if currently Held or Sustained.
        if let Some((i, v)) = self.voices.iter().enumerate().find(|(_, v)| {
            !v.dead
                && v.note == Some(note)
                && matches!(v.state, VoiceState::Held | VoiceState::Sustained)
        }) {
            return (i, v.rms >= SILENCE_RMS || v.state != VoiceState::Free);
        }

        // 2. Least-recently-used Free voice (round-robin across idle voices, zero latency).
        if let Some((i, _)) = self
            .voices
            .iter()
            .enumerate()
            .filter(|(_, v)| !v.dead && v.state == VoiceState::Free)
            .min_by_key(|(_, v)| (v.release_seq, v.note_on_seq))
        {
            return (i, false);
        }

        // 3. Quietest Releasing voice (least audible tail steal).
        if let Some((i, v)) = self
            .voices
            .iter()
            .enumerate()
            .filter(|(_, v)| !v.dead && v.state == VoiceState::Releasing)
            .min_by(|(_, a), (_, b)| {
                a.rms
                    .total_cmp(&b.rms)
                    .then_with(|| a.release_seq.cmp(&b.release_seq))
            })
        {
            return (i, v.rms >= SILENCE_RMS);
        }

        // 4. Oldest Sustained voice (key already lifted, held only by damper pedal).
        if let Some((i, _)) = self
            .voices
            .iter()
            .enumerate()
            .filter(|(_, v)| !v.dead && v.state == VoiceState::Sustained)
            .min_by_key(|(_, v)| v.note_on_seq)
        {
            return (i, true);
        }

        // 5. Oldest physically Held voice.
        let i = self
            .voices
            .iter()
            .enumerate()
            .filter(|(_, v)| !v.dead)
            .min_by_key(|(_, v)| v.note_on_seq)
            .map_or(0, |(i, _)| i);
        (i, true)
    }

    fn route_note_on(&mut self, stamp: u64, ch: u8, note: u8, vel: u8, out: &mut Vec<RoutedMidi>) {
        let (idx, mut needs_steal_fade) = self.pick_voice(note);
        let prev = self.voices[idx];
        if prev.state != VoiceState::Free && stamp <= prev.last_note_on_stamp {
            needs_steal_fade = true;
        }
        let seq = self.next_seq();

        let (on_stamp, steal_fade_at) = if needs_steal_fade {
            // Release the previous active note right away while the output fades to zero.
            if matches!(prev.state, VoiceState::Held | VoiceState::Sustained)
                && let Some(old_note) = prev.note
            {
                let off_stamp = stamp.max(prev.last_note_on_stamp.saturating_add(1));
                out.push(RoutedMidi {
                    voice: idx,
                    stamp: off_stamp,
                    data: [0x80 | prev.channel, old_note, 0],
                    len: 3,
                    steal_fade_at: None,
                });
            }
            let delayed = stamp
                .saturating_add(u64::from(STEAL_FADE_OUT))
                .max(prev.last_note_on_stamp.saturating_add(2));
            (delayed, Some(stamp))
        } else {
            (stamp, None)
        };

        out.push(RoutedMidi {
            voice: idx,
            stamp: on_stamp,
            data: [0x90 | ch, note, vel],
            len: 3,
            steal_fade_at,
        });

        self.voices[idx] = VoiceAlloc {
            state: VoiceState::Held,
            note: Some(note),
            channel: ch,
            note_on_seq: seq,
            release_seq: prev.release_seq,
            last_note_on_stamp: on_stamp,
            rms: prev.rms,
            quiet_chunks: 0,
            free_quiet_chunks: 0,
            dead: prev.dead,
        };
    }

    fn route_note_off(&mut self, stamp: u64, ch: u8, note: u8, vel: u8, out: &mut Vec<RoutedMidi>) {
        let mut matched = false;
        for idx in 0..self.voices.len() {
            if self.voices[idx].state == VoiceState::Held
                && self.voices[idx].note == Some(note)
                && self.voices[idx].channel == ch
            {
                self.release_voice(idx, stamp, vel, out);
                matched = true;
            }
        }
        if !matched {
            // Fallback: match regardless of channel (the firmware receives omni by default).
            for idx in 0..self.voices.len() {
                if self.voices[idx].state == VoiceState::Held && self.voices[idx].note == Some(note)
                {
                    self.release_voice(idx, stamp, vel, out);
                }
            }
        }
    }

    fn release_voice(&mut self, idx: usize, stamp: u64, vel: u8, out: &mut Vec<RoutedMidi>) {
        if self.sustain {
            self.voices[idx].state = VoiceState::Sustained;
            return;
        }
        let seq = self.next_seq();
        let v = &mut self.voices[idx];
        v.state = VoiceState::Releasing;
        v.release_seq = seq;
        v.quiet_chunks = 0;
        if let Some(note) = v.note {
            let off_stamp = stamp.max(v.last_note_on_stamp.saturating_add(1));
            out.push(RoutedMidi {
                voice: idx,
                stamp: off_stamp,
                data: [0x80 | v.channel, note, vel],
                len: 3,
                steal_fade_at: None,
            });
        }
    }

    fn route_sustain(&mut self, stamp: u64, down: bool, out: &mut Vec<RoutedMidi>) {
        self.sustain = down;
        if down {
            return;
        }
        for idx in 0..self.voices.len() {
            if self.voices[idx].state == VoiceState::Sustained {
                let seq = self.next_seq();
                let v = &mut self.voices[idx];
                v.state = VoiceState::Releasing;
                v.release_seq = seq;
                v.quiet_chunks = 0;
                if let Some(note) = v.note {
                    let off_stamp = stamp.max(v.last_note_on_stamp.saturating_add(1));
                    out.push(RoutedMidi {
                        voice: idx,
                        stamp: off_stamp,
                        data: [0x80 | v.channel, note, 0],
                        len: 3,
                        steal_fade_at: None,
                    });
                }
            }
        }
    }

    fn route_all_notes_off(&mut self, ev: MidiEvent, out: &mut Vec<RoutedMidi>) {
        self.sustain = false;
        for idx in 0..self.voices.len() {
            let seq = self.next_seq();
            let v = &mut self.voices[idx];
            if matches!(v.state, VoiceState::Held | VoiceState::Sustained) {
                v.state = VoiceState::Releasing;
                v.release_seq = seq;
                v.quiet_chunks = 0;
            }
            let stamp = ev.stamp.max(v.last_note_on_stamp.saturating_add(1));
            out.push(RoutedMidi {
                voice: idx,
                stamp,
                data: ev.data,
                len: ev.len,
                steal_fade_at: None,
            });
        }
    }
}

/// Per-voice smooth raised-cosine anti-click envelope for voice stealing.
#[derive(Debug, Clone, Copy)]
pub struct StealEnvelope {
    phase: StealPhase,
    gain: f32,
    pending_start: Option<u64>,
}

#[derive(Debug, Clone, Copy)]
enum StealPhase {
    Open,
    FadeOut { start_gain: f32, pos: u32 },
    MuteHold { pos: u32 },
    FadeIn { pos: u32 },
}

impl Default for StealEnvelope {
    fn default() -> Self {
        Self {
            phase: StealPhase::Open,
            gain: 1.0,
            pending_start: None,
        }
    }
}

impl StealEnvelope {
    /// Schedules a click-free fade-out -> mute-hold -> fade-in cycle starting at
    /// output codec sample `at_sample`.
    pub fn schedule(&mut self, at_sample: u64) {
        self.pending_start = Some(at_sample);
    }

    /// Resets to open unity gain (e.g. on reboot or panic).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Advances one codec sample at `sample_idx` and returns the smooth scalar gain in `[0, 1]`.
    #[inline]
    #[allow(clippy::cast_precision_loss)]
    pub fn next_gain(&mut self, sample_idx: u64) -> f32 {
        if let Some(start) = self.pending_start
            && sample_idx >= start
        {
            self.pending_start = None;
            self.phase = StealPhase::FadeOut {
                start_gain: self.gain,
                pos: 0,
            };
        }

        match self.phase {
            StealPhase::Open => {
                self.gain = 1.0;
            }
            StealPhase::FadeOut { start_gain, pos } => {
                let next_pos = pos + 1;
                let u = next_pos as f32 / STEAL_FADE_OUT as f32;
                self.gain = start_gain * 0.5 * (1.0 + (u * PI).cos());
                if next_pos >= STEAL_FADE_OUT {
                    self.gain = 0.0;
                    self.phase = StealPhase::MuteHold { pos: 0 };
                } else {
                    self.phase = StealPhase::FadeOut {
                        start_gain,
                        pos: next_pos,
                    };
                }
            }
            StealPhase::MuteHold { pos } => {
                self.gain = 0.0;
                let next_pos = pos + 1;
                if next_pos >= STEAL_MUTE_HOLD {
                    self.phase = StealPhase::FadeIn { pos: 0 };
                } else {
                    self.phase = StealPhase::MuteHold { pos: next_pos };
                }
            }
            StealPhase::FadeIn { pos } => {
                let next_pos = pos + 1;
                let u = next_pos as f32 / STEAL_FADE_IN as f32;
                self.gain = 0.5 * (1.0 - (u * PI).cos());
                if next_pos >= STEAL_FADE_IN {
                    self.gain = 1.0;
                    self.phase = StealPhase::Open;
                } else {
                    self.phase = StealPhase::FadeIn { pos: next_pos };
                }
            }
        }
        self.gain
    }
}

/// Symmetric interleaved stereo pan position in `[-1.0, +1.0]` for voice `v` out of `voices`.
///
/// Interleaves voices from the center outward in balanced L/R pairs so even 2- or 3-note
/// intervals sit symmetrically across the stereo field (`N = 4`: `-1/3, +1/3, -1, +1`;
/// `N = 8`: `-1/7, +1/7, -3/7, +3/7, -5/7, +5/7, -1, +1`).
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn voice_pan_position(voice: usize, voices: usize) -> f32 {
    if voices <= 1 {
        return 0.0;
    }
    let pair = voice / 2;
    let sign = if voice.is_multiple_of(2) { -1.0 } else { 1.0 };
    (sign * (2 * pair + 1) as f32 / (voices - 1) as f32).clamp(-1.0, 1.0)
}

/// Constant-power true-stereo panner preserving full stereo image at `pan == 0.0` and
/// cross-feeding the attenuated side into the target side so single-channel content
/// (e.g. L/R filter split or stereo delay taps) is never lost at hard pan.
#[inline]
#[must_use]
pub fn pan_stereo(sample: [f32; 2], pan: f32) -> [f32; 2] {
    let pan = pan.clamp(-1.0, 1.0);
    if pan.abs() < 1e-6 {
        return sample;
    }
    let amt = pan.abs();
    let (sin_a, cos_a) = (amt * std::f32::consts::FRAC_PI_2).sin_cos();
    let mix = (1.0 + sin_a * sin_a).sqrt();
    let blend = amt * 0.5;
    let [left, right] = sample;
    if pan > 0.0 {
        [cos_a * left, mix * ((1.0 - blend) * right + blend * left)]
    } else {
        [mix * ((1.0 - blend) * left + blend * right), cos_a * right]
    }
}

