//! The host's side of Bluebox: transport, MIDI clock, held notes and sequencer start/stop, taken from the plugin's lib.rs
//! (`impl Bluebox`) without its plugin-format parts. The `Host` struct holds the fields these functions use.
use std::sync::Arc; use std::sync::atomic::Ordering; use std::time::{Duration, Instant};
use crate::engine::{self, CODEC_RATE, Engine, MidiEvent, Shared, Status}; use crate::resampler::HostResampler; use crate::settings::{OversamplingMode, SeqMode};
const OFFLINE_WAIT_LIMIT: Duration = Duration::from_secs(30);
pub struct Host { pub shared: Arc<Shared>, pub engine: Option<Engine>, pub host_rate: f64, pub step: f64, pub resampler: HostResampler, was_playing: bool, next_tick: f64, free_tick_phase: f64, held_counts: [u8; 128], held_total: u16, last_boot_gen: u32, last_panic_gen: u32, last_midi_stamp: u64, last_host_sync: bool, last_seq_mode: SeqMode, pub offline: bool }
impl Host { pub fn new(shared: Arc<Shared>, rate: f64) -> Self { Self { shared, engine: None, host_rate: rate, step: CODEC_RATE / rate, resampler: HostResampler::new(rate), was_playing: false, next_tick: 0.0, free_tick_phase: 0.0, held_counts: [0; 128], held_total: 0, last_boot_gen: 0, last_panic_gen: 0, last_midi_stamp: 0, last_host_sync: false, last_seq_mode: SeqMode::default(), offline: false } } }

/// Fixed-capacity stack buffer for MIDI events sharing one sample offset, so Note Off /
/// All Notes Off are processed before Note On at the same timestamp (e.g. DAW loop wraps).
pub struct SameTickMidi {
    pub timing: u32,
    pub events: [([u8; 3], u8); 32],
    pub len: usize,
}

impl SameTickMidi {
    pub const fn new() -> Self {
        Self {
            timing: 0,
            events: [([0; 3], 0); 32],
            len: 0,
        }
    }

    const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn push(&mut self, timing: u32, bytes: &[u8]) {
        if self.len == 0 {
            self.timing = timing;
        }
        let mut data = [0u8; 3];
        let n = bytes.len().min(3);
        data[..n].copy_from_slice(&bytes[..n]);
        #[allow(clippy::cast_possible_truncation)]
        {
            self.events[self.len] = (data, n as u8);
        }
        self.len += 1;
    }

    pub const fn clear(&mut self) {
        self.len = 0;
    }
}

/// How 24 PPQN `0xF8` clock ticks are generated across sub-intervals of one audio block.
#[derive(Clone, Copy)]
pub enum ClockPlan {
    None,
    BeatLocked {
        start_tick: f64,
        samples_per_tick: f64,
    },
    Free {
        tempo: f64,
        /// If `false`, emit ticks only while `held_notes != 0 || seq_running`.
        always: bool,
    },
}

impl Host {
    /// Updates whether the host is rendering offline and notifies the engine thread.
    pub fn set_offline(&mut self, offline: bool) {
        if self.offline != offline {
            self.offline = offline;
            self.shared.offline.store(offline, Ordering::Release);
            if let Some(e) = &self.engine {
                e.wake();
            }
        }
    }

    /// Whether offline rendering still needs to wait for the engine to finish booting
    /// (or finish switching oversampling to the configured offline ratio).
    pub fn needs_offline_wait(&self) -> bool {
        if !self.offline {
            return false;
        }
        if self.engine.as_ref().is_some_and(|e| e.audio.is_abandoned()) {
            return false;
        }
        match self.shared.status() {
            Status::NoFirmware | Status::Failed | Status::WrongOs => false,
            Status::Idle | Status::Booting => true,
            Status::Running => {
                self.shared.active_oversampling() != Some(self.shared.desired_oversampling(true))
                    || self.shared.active_polyphony() != Some(self.shared.polyphony())
            }
        }
    }

    /// Blocks (allocation-free) until the engine finishes booting at the configured
    /// offline oversampling ratio, fails, or times out.
    pub fn wait_for_ready(&self) {
        let start = Instant::now();
        while self.needs_offline_wait() {
            if let Some(e) = &self.engine {
                e.wake();
            }
            if start.elapsed() >= OFFLINE_WAIT_LIMIT {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Queues one MIDI message `offset` host samples into the current block.
    pub fn queue_midi(&mut self, offset: u32, bytes: &[u8]) {
        let Some(e) = self.engine.as_mut() else {
            return;
        };
        let mut data = [0u8; 3];
        let len = bytes.len().min(3);
        data[..len].copy_from_slice(&bytes[..len]);
        let consumed = self.shared.consumed.load(Ordering::Relaxed);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let raw_stamp = consumed + (f64::from(offset) * self.step) as u64 + engine::latency();
        let stamp = raw_stamp.max(self.last_midi_stamp);
        self.last_midi_stamp = stamp;
        #[allow(clippy::cast_possible_truncation)]
        let mut ev = MidiEvent {
            stamp,
            data,
            len: len as u8,
        };
        if !self.offline {
            let _ = e.midi.push(ev);
            return;
        }
        let mut spins = 0u32;
        let start = Instant::now();
        while let Err(rtrb::PushError::Full(returned)) = e.midi.push(ev) {
            ev = returned;
            if e.midi.is_abandoned()
                || self.shared.status().needs_files()
                || start.elapsed() >= OFFLINE_WAIT_LIMIT
            {
                break;
            }
            e.wake();
            if spins < 8 {
                spins += 1;
                std::thread::yield_now();
            } else {
                std::thread::sleep(Duration::from_micros(50));
            }
        }
    }


    /// Prepares beat-locked 24 PPQN clock parameters for the current block, resyncing on
    /// transport jumps.
    pub fn prepare_beat_clock(
        &mut self,
        playing: bool,
        tempo: Option<f64>,
        beats: Option<f64>,
    ) -> Option<(f64, f64)> {
        let (Some(tempo), Some(beats)) = (tempo, beats) else {
            return None;
        };
        if !playing || !tempo.is_finite() || tempo <= 0.0 || !beats.is_finite() {
            return None;
        }
        let samples_per_tick = self.host_rate * 60.0 / tempo / 24.0;
        let start_tick = beats * 24.0;
        if self.next_tick < start_tick - 1.0 || self.next_tick > start_tick + 1.5 {
            // The host jumped or wrapped a loop: pick up the clock from here (with a tiny
            // epsilon so floating-point drift like 0.000001 at loop start keeps the downbeat).
            self.next_tick = (start_tick - 1e-4).ceil();
        }
        Some((start_tick, samples_per_tick))
    }

    /// Emits beat-locked `0xF8` ticks whose integer host sample offset is strictly `< to`.
    pub fn beat_clock_slice(&mut self, start_tick: f64, samples_per_tick: f64, to: usize) {
        #[allow(clippy::cast_precision_loss)]
        let max_tick = start_tick + to as f64 / samples_per_tick;
        while self.next_tick < max_tick + 1e-9 {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let off = ((self.next_tick - start_tick).max(0.0) * samples_per_tick) as usize;
            if off >= to {
                break;
            }
            #[allow(clippy::cast_possible_truncation)]
            self.queue_midi(off as u32, &[0xF8]);
            self.next_tick += 1.0;
        }
    }

    /// Emits free-running 24 PPQN `0xF8` MIDI clock ticks at `tempo` BPM across `[from, to)`.
    pub fn free_clock_slice(&mut self, tempo: f64, from: usize, to: usize) {
        let frames = to.saturating_sub(from);
        if !tempo.is_finite() || tempo <= 0.0 || frames == 0 {
            return;
        }
        let ticks_per_sample = tempo * 24.0 / (60.0 * self.host_rate);
        let phase = self.free_tick_phase;
        #[allow(clippy::cast_precision_loss)]
        let end = phase + frames as f64 * ticks_per_sample;
        let mut next = phase.ceil();
        while next < end {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let rel = ((next - phase).max(0.0) / ticks_per_sample) as usize;
            if rel >= frames {
                break;
            }
            #[allow(clippy::cast_possible_truncation)]
            self.queue_midi((from + rel) as u32, &[0xF8]);
            next += 1.0;
        }
        self.free_tick_phase = end - end.floor();
    }

    /// Advances the block's `0xF8` clock plan across `[from, to)`.
    pub fn advance_clock(&mut self, plan: &ClockPlan, from: usize, to: usize) {
        if from >= to {
            return;
        }
        match *plan {
            ClockPlan::None => {}
            ClockPlan::BeatLocked {
                start_tick,
                samples_per_tick,
            } => self.beat_clock_slice(start_tick, samples_per_tick, to),
            ClockPlan::Free { tempo, always } => {
                if always || self.held_total > 0 || self.shared.seq_running.load(Ordering::Relaxed)
                {
                    self.free_clock_slice(tempo, from, to);
                } else {
                    self.free_tick_phase = 0.0;
                }
            }
        }
    }

    /// Clears all tracked held notes.
    pub fn clear_held_notes(&mut self) {
        self.held_counts = [0; 128];
        self.held_total = 0;
    }

    /// Flushes a batch of MIDI events sharing one sample offset, ordering Note Off /
    /// All Notes Off before Note On so loop-boundary collisions restart cleanly without
    /// a spurious stop.
    pub fn flush_midi_batch(&mut self, batch: &SameTickMidi, host_sync: bool, seq_mode: SeqMode) {
        if batch.is_empty() {
            return;
        }
        let timing = batch.timing;
        let was_held = self.held_total > 0;
        let mut any_release = false;

        // Pass 1: Note Off and CC 120/123 (All Sound/Notes Off).
        for &(data, raw_len) in &batch.events[..batch.len] {
            let status = data[0] & 0xF0;
            let len = usize::from(raw_len).min(3);
            if status == 0x80 || (status == 0x90 && data[2] == 0) {
                let note = usize::from(data[1] & 0x7F);
                if self.held_counts[note] > 0 {
                    self.held_counts[note] -= 1;
                    self.held_total -= 1;
                    any_release = true;
                    if self.held_counts[note] == 0 {
                        self.queue_midi(timing, &data[..len]);
                    }
                } else {
                    self.queue_midi(timing, &data[..len]);
                }
            } else if status == 0xB0 && matches!(data[1], 120 | 123) {
                self.queue_midi(timing, &data[..len]);
                if self.held_total > 0 {
                    any_release = true;
                }
                self.clear_held_notes();
            }
        }

        // Pass 2: Start/restart sequencer once before any Note On(s) at this timestamp.
        let any_note_on = batch.events[..batch.len]
            .iter()
            .any(|&(d, _)| (d[0] & 0xF0) == 0x90 && d[2] > 0);
        if any_note_on && seq_mode == SeqMode::Note {
            if host_sync {
                self.queue_midi(timing, &[0xFA]);
                if !self.was_playing {
                    self.free_tick_phase = 0.0;
                }
            } else {
                self.queue_midi(timing, &[engine::INTERNAL_SEQ_RESTART]);
            }
        }

        // Pass 3: Note On and all remaining MIDI messages (program changes ignored).
        for &(data, raw_len) in &batch.events[..batch.len] {
            let status = data[0] & 0xF0;
            if status == 0xC0
                || status == 0x80
                || (status == 0x90 && data[2] == 0)
                || (status == 0xB0 && matches!(data[1], 120 | 123))
            {
                continue;
            }
            let len = match status {
                0xD0 => 2,
                _ => usize::from(raw_len).min(3),
            };
            if status == 0x90 && data[2] > 0 {
                let note = usize::from(data[1] & 0x7F);
                if self.held_counts[note] < u8::MAX {
                    self.held_counts[note] += 1;
                    self.held_total += 1;
                }
            }
            self.queue_midi(timing, &data[..len]);
        }

        // Pass 4: Stop sequencer only if all notes released and no Note On arrived here.
        if was_held
            && any_release
            && self.held_total == 0
            && !any_note_on
            && seq_mode == SeqMode::Note
        {
            self.stop_sequencer(timing, host_sync);
        }
    }

    /// Stops the sequencer immediately at `offset` via MIDI Stop (`0xFC`) or `SeqSet(false)`.
    pub fn stop_sequencer(&mut self, offset: u32, host_sync: bool) {
        if host_sync {
            self.queue_midi(offset, &[0xFC]);
        } else {
            self.queue_midi(offset, &[engine::INTERNAL_SEQ_STOP]);
        }
    }

    /// Returns the `0xF8` clock plan while the DAW transport is playing.
    pub fn playing_clock_plan(
        &mut self,
        started_now: bool,
        tempo: Option<f64>,
        beats: Option<f64>,
    ) -> ClockPlan {
        if started_now {
            self.next_tick = beats.map_or(0.0, |b| (b * 24.0).ceil());
        }
        if let Some((start_tick, samples_per_tick)) = self.prepare_beat_clock(true, tempo, beats) {
            ClockPlan::BeatLocked {
                start_tick,
                samples_per_tick,
            }
        } else if let Some(bpm) = tempo
            && bpm.is_finite()
            && bpm > 0.0
        {
            if started_now {
                self.free_tick_phase = 0.0;
            }
            ClockPlan::Free {
                tempo: bpm,
                always: true,
            }
        } else {
            ClockPlan::None
        }
    }

    /// Synchronises sequencer start/stop at the start of an audio block and returns the
    /// [`ClockPlan`] used to interleave `0xF8` ticks with the block's MIDI events.
    pub fn begin_block_transport(
        &mut self,
        host_sync: bool,
        seq_mode: SeqMode,
        playing: bool,
        tempo: Option<f64>,
        beats: Option<f64>,
    ) -> ClockPlan {
        let boot_gen = self.shared.boot_gen.load(Ordering::Acquire);
        if boot_gen != self.last_boot_gen {
            self.last_boot_gen = boot_gen;
            self.was_playing = false;
            self.free_tick_phase = 0.0;
            self.last_midi_stamp = 0;
        }
        let panic_gen = self.shared.panic_gen.load(Ordering::Acquire);
        if panic_gen != self.last_panic_gen {
            self.last_panic_gen = panic_gen;
            self.clear_held_notes();
        }
        if seq_mode != self.last_seq_mode {
            self.last_seq_mode = seq_mode;
            match seq_mode {
                SeqMode::Disabled => self.stop_sequencer(0, host_sync),
                SeqMode::Note if self.held_total == 0 => self.stop_sequencer(0, host_sync),
                SeqMode::Note => {}
                SeqMode::Enabled => self.was_playing = false,
            }
        }
        let free_tempo = tempo.filter(|&t| t.is_finite() && t > 0.0).unwrap_or(120.0);
        match seq_mode {
            SeqMode::Enabled => {
                if !host_sync {
                    self.last_host_sync = false;
                    self.free_tick_phase = 0.0;
                    if playing != self.was_playing {
                        self.was_playing = playing;
                        self.shared.send(engine::Control::SeqSet(playing));
                    }
                    return ClockPlan::None;
                }
                if !self.last_host_sync {
                    self.was_playing = false;
                    self.free_tick_phase = 0.0;
                }
                self.last_host_sync = true;
                let started_now = playing && !self.was_playing;
                if playing != self.was_playing {
                    self.queue_midi(0, if playing { &[0xFA] } else { &[0xFC] });
                    self.was_playing = playing;
                }
                if playing {
                    self.playing_clock_plan(started_now, tempo, beats)
                } else if self.shared.seq_running.load(Ordering::Relaxed) {
                    ClockPlan::Free {
                        tempo: free_tempo,
                        always: true,
                    }
                } else {
                    self.free_tick_phase = 0.0;
                    ClockPlan::None
                }
            }
            SeqMode::Note => {
                self.last_host_sync = host_sync;
                let stopped_now = self.was_playing && !playing;
                let started_now = !self.was_playing && playing;
                self.was_playing = playing;
                if stopped_now {
                    self.clear_held_notes();
                    self.stop_sequencer(0, host_sync);
                }
                if !host_sync {
                    self.free_tick_phase = 0.0;
                    ClockPlan::None
                } else if playing {
                    self.playing_clock_plan(started_now, tempo, beats)
                } else {
                    ClockPlan::Free {
                        tempo: free_tempo,
                        always: false,
                    }
                }
            }
            SeqMode::Disabled => {
                self.last_host_sync = host_sync;
                let started_now = !self.was_playing && playing;
                self.was_playing = playing;
                if host_sync && playing {
                    self.playing_clock_plan(started_now, tempo, beats)
                } else {
                    self.free_tick_phase = 0.0;
                    ClockPlan::None
                }
            }
        }
    }


    /// Exact end-to-end latency in host samples for DAW Plugin Delay Compensation (PDC):
    /// scheduling buffer (`engine::latency()`) + voice pipeline (`VOICE_DELAY = 48`) + the analog
    /// oscillators' projection ring (`OSC_DELAY = 15.5 / os_factor`) + VCA limiter
    /// (`LIMIT_DELAY = 14 / os_factor`) + active output resampler group delay.
    #[must_use]
    pub fn total_latency_host_samples(&self, os: OversamplingMode) -> u32 {
        #[allow(clippy::cast_precision_loss)]
        let codec_delay = engine::latency() as f64
            + bluebox_board::pipeline::VOICE_DELAY as f64
            + (bluebox_analog::osc::OSC_DELAY + bluebox_analog::vca::LIMIT_DELAY as f64)
                / os.factor() as f64
            + self.resampler.delay_48k();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            (codec_delay / self.step).round() as u32
        }
    }

}

/// Pulls the next 48 kHz stereo codec sample from `engine`, blocking allocation-free in
/// offline mode so faster-than-realtime DAW renders never drop audio.
pub fn pull_sample(engine: Option<&mut Engine>, shared: &Shared, offline: bool) -> [f32; 2] {
    let Some(e) = engine else {
        return [0.0; 2];
    };
    if let Ok(s) = e.audio.pop() {
        let consumed = shared.consumed.fetch_add(1, Ordering::Release) + 1;
        if offline && consumed.is_multiple_of(128) {
            e.wake();
        }
        return s;
    }
    if !offline {
        if shared.status() != Status::Booting {
            shared.dropouts.fetch_add(1, Ordering::Relaxed);
        }
        return [0.0; 2];
    }
    pull_offline(e, shared)
}

/// Blocking (allocation-free) sample pull used during offline rendering.
pub fn pull_offline(e: &mut Engine, shared: &Shared) -> [f32; 2] {
    let mut spins = 0u32;
    let start = Instant::now();
    loop {
        e.wake();
        if let Ok(s) = e.audio.pop() {
            shared.consumed.fetch_add(1, Ordering::Release);
            return s;
        }
        if e.audio.is_abandoned() || shared.status().needs_files() {
            return [0.0; 2];
        }
        if start.elapsed() >= OFFLINE_WAIT_LIMIT {
            shared.dropouts.fetch_add(1, Ordering::Relaxed);
            return [0.0; 2];
        }
        if spins < 8 {
            spins += 1;
            std::thread::yield_now();
        } else {
            std::thread::sleep(Duration::from_micros(50));
        }
    }
}

