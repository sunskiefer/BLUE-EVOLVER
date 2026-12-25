//! Global settings: one file per machine (`settings.json` in the data folder), shared by
//! every instance and project. They are not saved with projects or programs.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The VCA gate add-on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GateMode {
    /// Stock VCA.
    #[default]
    Off,
    /// Zero-cross gate.
    ZeroCross,
    /// Zero-cross gate with all four oscillators restarted at note onset.
    XGate,
}

/// How the step sequencer responds to the DAW transport and MIDI notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum SeqMode {
    /// Start/restart the sequencer on each MIDI note and stop when all notes release (or
    /// when the DAW stops).
    #[default]
    Note = 0,
    /// Keep the sequencer stopped (DAW clock still drives clock-synced LFOs and delays).
    Disabled = 1,
    /// Always run the sequencer with the DAW transport, regardless of MIDI notes.
    Enabled = 2,
}

impl SeqMode {
    /// Converts a stored atomic byte back to [`SeqMode`].
    #[must_use]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Disabled,
            2 => Self::Enabled,
            _ => Self::Note,
        }
    }
}

/// Analog voice and codec oversampling ratio (multiples of 48 kHz).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum OversamplingMode {
    /// 2× (96 kHz analog rate — lowest CPU, realtime default).
    #[default]
    X2 = 0,
    /// 4× (192 kHz analog rate).
    X4 = 1,
    /// 8× (384 kHz analog rate — reference fidelity).
    X8 = 2,
    /// 16× (768 kHz analog rate — ultra-clean offline default).
    X16 = 3,
}

impl OversamplingMode {
    /// Converts a stored atomic byte back to [`OversamplingMode`].
    #[must_use]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::X4,
            2 => Self::X8,
            3 => Self::X16,
            _ => Self::X2,
        }
    }

    /// Converts to the codec's [`ad1836::Oversampling`] ratio.
    #[must_use]
    pub const fn to_codec(self) -> ad1836::Oversampling {
        match self {
            Self::X2 => ad1836::Oversampling::X2,
            Self::X4 => ad1836::Oversampling::X4,
            Self::X8 => ad1836::Oversampling::X8,
            Self::X16 => ad1836::Oversampling::X16,
        }
    }

    /// Integer oversampling factor (2, 4, 8 or 16).
    #[must_use]
    pub const fn factor(self) -> usize {
        self.to_codec().factor()
    }
}

/// Polyphony mode: number of full synth voices run in parallel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum PolyphonyMode {
    /// Monophonic: single emulated board (default).
    #[default]
    Off = 0,
    /// 4-voice polyphony (4 parallel emulated boards).
    X4 = 1,
    /// 8-voice polyphony (8 parallel emulated boards).
    X8 = 2,
}

impl PolyphonyMode {
    /// Converts a stored atomic byte back to [`PolyphonyMode`].
    #[must_use]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::X4,
            2 => Self::X8,
            _ => Self::Off,
        }
    }

    /// Number of active synth voices (`1`, `4`, or `8`).
    #[must_use]
    pub const fn voices(self) -> usize {
        match self {
            Self::Off => 1,
            Self::X4 => 4,
            Self::X8 => 8,
        }
    }
}

/// Settings that are not program parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)]
pub struct Settings {
    /// Folder with the user's OS files (`None`: the standard places).
    pub firmware_dir: Option<PathBuf>,
    /// VCA gate mode (x-gate VCA off by default).
    pub gate: GateMode,
    /// Thru-zero FM destinations in the mod matrix.
    pub tzfm: bool,
    /// Band-limited math oscillators for osc 3/4.
    pub math_osc: bool,
    /// High-quality 48 kHz DSP FX (fractional Tuned Feedback, cubic `f32` delay, anti-aliased
    /// Output Distortion & Grunge) in place of stock 16-bit integer DSP FX (`false` = Stock by default).
    pub hq_dsp_fx: bool,
    /// Follow the host's transport (MIDI clock into the emulator).
    pub host_sync: bool,
    /// Analog/codec oversampling ratio for realtime playback (2× by default).
    pub oversampling: OversamplingMode,
    /// Analog/codec oversampling ratio for offline rendering (16× by default).
    pub offline_oversampling: OversamplingMode,
    /// Subtle animated 3D blueprint background behind the editor (on by default).
    pub bg_animation: bool,
    /// The user's own program names, keyed by [`program_key`] of the program's contents,
    /// so a name follows the sound into any bank, slot or programs file.
    pub program_names: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            firmware_dir: None,
            gate: GateMode::Off,
            tzfm: true,
            math_osc: true,
            hq_dsp_fx: false,
            host_sync: true,
            oversampling: OversamplingMode::X2,
            offline_oversampling: OversamplingMode::X16,
            bg_animation: true,
            program_names: BTreeMap::new(),
        }
    }
}

/// Longest program name kept, in characters.
pub const NAME_LEN: usize = 24;

/// The key of a program's contents in [`Settings::program_names`]: its 64-bit FNV-1a
/// hash, in hex.
#[must_use]
pub fn program_key(params: &[u8; 192]) -> String {
    let hash = params.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

impl Settings {
    /// The user's name for a program, if they gave it one.
    #[must_use]
    pub fn program_name(&self, params: &[u8; 192]) -> Option<&str> {
        self.program_names
            .get(&program_key(params))
            .map(String::as_str)
    }

    /// Names a program; an empty (or all-blank) name removes the user's name.
    pub fn rename_program(&mut self, params: &[u8; 192], name: &str) {
        let name: String = name.trim().chars().take(NAME_LEN).collect();
        let key = program_key(params);
        if name.is_empty() {
            self.program_names.remove(&key);
        } else {
            self.program_names.insert(key, name);
        }
    }
}

impl Settings {
    /// Effective oversampling ratio for realtime (`offline == false`) or offline rendering.
    #[must_use]
    pub const fn effective_oversampling(&self, offline: bool) -> OversamplingMode {
        if offline {
            self.offline_oversampling
        } else {
            self.oversampling
        }
    }

    /// Whether switching from `self` to `other` needs the board rebuilt.
    #[must_use]
    pub fn needs_restart(&self, other: &Self) -> bool {
        self.firmware_dir != other.firmware_dir
            || self.tzfm != other.tzfm
            || self.math_osc != other.math_osc
            || self.hq_dsp_fx != other.hq_dsp_fx
            || self.oversampling != other.oversampling
    }
}

/// Bluebox's own data folder: where the OS files go by default.
///
/// The crate's own unit tests get a scratch folder per test thread instead (see
/// `tests::scratch_data_dir`), so they never touch the user's real one.
#[must_use]
pub fn data_dir() -> Option<PathBuf> {
    #[cfg(test)]
    {
        Some(tests::scratch_data_dir())
    }
    #[cfg(not(test))]
    {
        data_dir_from(|k| std::env::var_os(k))
    }
}

/// The data folder for the environment that `var` reads.
fn data_dir_from(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    let home = var("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        home.map(|h| h.join("Library/Application Support/Bluebox"))
    } else if cfg!(target_os = "windows") {
        var("APPDATA").map(|a| PathBuf::from(a).join("Bluebox"))
    } else {
        var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home.map(|h| h.join(".local/share")))
            .map(|d| d.join("bluebox"))
    }
}

/// The settings file: `settings.json` in the data folder.
#[must_use]
pub fn file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("settings.json"))
}

impl Settings {
    /// The machine's settings, or the defaults when there is no settings file yet (or it
    /// cannot be read).
    #[must_use]
    pub fn load() -> Self {
        file().map(|f| Self::load_from(&f)).unwrap_or_default()
    }

    /// The settings in `path`, or the defaults.
    #[must_use]
    pub fn load_from(path: &std::path::Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Writes the settings to the settings file, replacing it in one step.
    ///
    /// # Errors
    /// When there is no data folder or the file cannot be written.
    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&file().ok_or_else(|| std::io::Error::other("no data folder"))?)
    }

    /// Writes the settings to `path`, replacing it in one step.
    ///
    /// # Errors
    /// When the file cannot be written.
    pub fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let pid = std::process::id();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("settings.json");
        let tmp = path.with_file_name(format!("{file_name}.{pid}.{seq}.tmp"));
        let bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        if let Err(e) = std::fs::write(&tmp, bytes) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        if let Err(e) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(())
    }
}

/// Places searched for the OS files when no folder is configured: the data folder, then
/// `BLUEBOX_OS_DIR`.
pub fn default_dirs() -> impl Iterator<Item = PathBuf> {
    data_dir()
        .into_iter()
        .chain(std::env::var_os(bluebox_os::locate::ENV).map(PathBuf::from))
}

