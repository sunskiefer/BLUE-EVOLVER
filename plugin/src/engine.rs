//! One instance: the settings the pages and MPC share, Bluebox's engine, and the calls of the MPC wrapper (wrapper/engine.h).
//!
//! The sound is made by Bluebox's own engine thread (upstream/bluebox/src/engine.rs) a fixed time ahead; MPC's audio thread only
//! takes it from a queue, so a heavy sound can never hold up MPC itself. Transport, clock and held notes go through Bluebox's own host code.
use crate::gen_::{K, N, PRM, VERSION}; use crate::store::{self, Bank, Prog};
use bluebox::{engine::{self as be, Control, Engine, Shared, Status}, host::{Host, SameTickMidi}, settings::{GateMode, OversamplingMode, PolyphonyMode, SeqMode, Settings}, table};
use std::cell::UnsafeCell; use std::ffi::{CStr, c_char, c_int, c_void}; use std::sync::{Arc, Mutex, MutexGuard, atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering::*}};

pub const RING: usize = 8192; pub const P0: usize = 4; pub const S0: usize = P0 + 128; pub const MODEL: usize = P0 + 192;
/// Per project, not per sound: voices, quality, effects, osc 3/4, clock, MIDI channel, thru-zero FM, VCA gate, sequencer mode.
pub const OPT: [(&str, i32, i32); 9] = [("voices", 1, 0), ("qual", 1, 0), ("hq", 1, 0), ("math", 1, 1), ("sync", 1, 1), ("midich", 16, 0), ("tz", 1, 1), ("gate", 2, 0), ("seqm", 2, 0)];
#[derive(Clone)] pub struct M { pub q: Prog, pub reference: Prog, pub prog: usize, pub bank: Arc<Bank>, pub opt: [i32; 9], pub undo: Vec<Prog> }
impl M {
    pub fn get(&self, k: usize) -> i32 { if k == K::preset as usize { self.prog as i32 } else if k == MODEL { i32::from(self.q.f) } else if (P0..MODEL).contains(&k) { i32::from(self.q.p[k - P0]) } else { 0 } }
    pub fn name(&self) -> String { self.q.label() }
}
pub struct Ov { pub kind: u8, pub title: String, pub path: Vec<(String, std::path::PathBuf)>, pub list: Vec<(String, bool, std::path::PathBuf)>, pub sel: usize, pub top: usize, pub text: String, pub job: u8, pub busy: bool }
/// What the pages remember per instance.
pub struct Ui { pub sel: Option<usize>, pub cur: usize, pub bank: String, pub amount: i32, pub scope: i32, pub track: i32, pub step: usize, pub fft: i32, pub hold: bool, pub ov: Option<Ov>, pub msg: String, pub msg_until: f64, pub last: Vec<(String, std::path::PathBuf)> }
pub struct Inst {
    pub id: AtomicI32, pub m: Mutex<M>, pub ui: Mutex<Ui>, pub changed: [AtomicU8; N], pub report: AtomicI32, pub fingers: AtomicI32, pub page: AtomicI32, pub wheel: AtomicI32, pub wheel_acc: AtomicI32,
    pub sh: Arc<Shared>, host: UnsafeCell<Host>, ring: Box<[AtomicU64]>, pub wpos: AtomicU64, midi: Mutex<Vec<[u8; 3]>>, song: [AtomicU64; 2], playing: AtomicBool, since: AtomicU64, block: AtomicUsize, state: Mutex<Option<String>>,
}
unsafe impl Sync for Inst {} unsafe impl Send for Inst {} // `host` belongs to MPC's audio calls (render), one at a time per instance, and to create/destroy

pub static REG: Mutex<Vec<Arc<Inst>>> = Mutex::new(vec![]);
pub fn reg() -> MutexGuard<'static, Vec<Arc<Inst>>> { REG.lock().unwrap_or_else(|e| e.into_inner()) }
pub fn log(s: &str) {
    static L: Mutex<(u64, Option<std::fs::File>)> = Mutex::new((0, None)); use std::io::Write; let mut g = L.lock().unwrap_or_else(|e| e.into_inner()); if g.0 > 200_000 { return; }
    if g.1.is_none() { let d = store::lib().dir.clone(); if d.as_os_str().is_empty() { return; } g.1 = std::fs::File::create(d.join("blue-evolver.log")).ok(); }
    let t = now(); if let Some(f) = &mut g.1 { let _ = writeln!(f, "[{:9.3}] {s}", t / 1e3); } g.0 += s.len() as u64 + 14;
}
pub fn now() -> f64 { let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 }; unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) }; t.tv_sec as f64 * 1e3 + t.tv_nsec as f64 / 1e6 }
/// Work that may take time (files): one thread for all instances, off the sound and the screen.
pub fn job(f: impl FnOnce() + Send + 'static) { use std::sync::mpsc::*; static Q: Mutex<Option<Sender<Box<dyn FnOnce() + Send>>>> = Mutex::new(None); let mut g = Q.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() { let (s, r) = channel::<Box<dyn FnOnce() + Send>>(); let _ = std::thread::Builder::new().name("blue-files".into()).spawn(move || for f in r { let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)); }); *g = Some(s); } let _ = g.as_ref().unwrap().send(Box::new(f)); }
fn model(f: u8) -> bluebox_analog::filter::FilterType { bluebox_analog::filter::FilterType::ALL[usize::from(f).min(11)] }

impl Inst {
    fn new() -> Self {
        let bank = store::lib().banks.first().cloned().unwrap_or_default(); let q = bank.singles.first().cloned().unwrap_or_else(Prog::plain); let sh = be::shared(); sh.set_filter_type(model(q.f));
        Self { id: AtomicI32::new(-1), m: Mutex::new(M { q: q.clone(), reference: q, prog: 0, bank: bank.clone(), opt: OPT.map(|o| o.2), undo: vec![] }),
            ui: Mutex::new(Ui { sel: None, cur: 0, bank: bank.name.clone(), amount: 25, scope: 0, track: 0, step: 0, fft: 1, hold: false, ov: None, msg: String::new(), msg_until: 0.0, last: vec![] }),
            changed: [const { AtomicU8::new(0) }; N], report: AtomicI32::new(0), fingers: AtomicI32::new(0), page: AtomicI32::new(-1), wheel: AtomicI32::new(5000), wheel_acc: AtomicI32::new(0),
            sh: sh.clone(), host: UnsafeCell::new(Host::new(sh, 44_100.0)), ring: (0..RING).map(|_| AtomicU64::new(0)).collect(), wpos: AtomicU64::new(0), midi: Mutex::new(Vec::with_capacity(256)), song: [const { AtomicU64::new(0) }; 2], playing: AtomicBool::new(false), since: AtomicU64::new(0), block: AtomicUsize::new(0), state: Mutex::new(None) }
    }
    pub fn m(&self) -> MutexGuard<'_, M> { self.m.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn ui(&self) -> MutexGuard<'_, Ui> { self.ui.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn tell(&self, k: usize) { self.changed[k].store(1, Relaxed); }
    pub fn tell_all(&self) { for k in K::preset as usize..N { self.tell(k); } }
    pub fn say(&self, s: impl Into<String>, secs: f64) { let mut u = self.ui(); u.msg = s.into(); u.msg_until = now() + secs * 1e3; }
    /// 0 no OS, 1 starting, 2 running, 3 doesn't start.
    pub fn status(&self) -> u8 { match self.sh.status() { Status::Running => 2, Status::Booting => 1, Status::Failed | Status::WrongOs => 3, _ => 0 } }
    /// Per cent of real time.
    pub fn speed(&self) -> u32 { (self.sh.speed_milli.load(Relaxed) / 10).min(999) }
    fn settings(&self) -> Settings { let o = self.m().opt; Settings { firmware_dir: Some(store::lib().dir.clone()), gate: [GateMode::Off, GateMode::ZeroCross, GateMode::XGate][o[7] as usize], tzfm: o[6] == 1, math_osc: o[3] == 1, hq_dsp_fx: o[2] == 1, host_sync: o[4] == 1, oversampling: if o[1] == 1 { OversamplingMode::X4 } else { OversamplingMode::X2 }, ..Settings::default() } }
    /// Changes one setting; `ui`: from the pages, so MPC hears of it.
    pub fn set(&self, k: usize, v: i32, ui: bool) {
        let v = v.clamp(PRM[k].min, PRM[k].max); let mut m = self.m(); if m.get(k) == v { return; } if k == K::preset as usize { drop(m); self.program(v as usize); return; }
        if k == MODEL { m.q.f = v as u8; self.sh.set_filter_type(model(v as u8)); self.sh.send(Control::FilterType(model(v as u8))); } else if (P0..MODEL).contains(&k) { m.q.p[k - P0] = v as u8; self.sh.send(Control::Param((k - P0) as u8, v as u8)); } drop(m); if ui { self.tell(k); }
    }
    fn send_all(&self) { let m = self.m(); self.sh.set_filter_type(model(m.q.f)); self.sh.send(Control::FilterType(model(m.q.f))); self.sh.send(Control::Load(Box::new(m.q.p))); }
    pub fn program(&self, p: usize) { { let mut m = self.m(); let b = m.bank.clone(); let Some(w) = b.singles.get(p) else { drop(m); self.tell(K::preset as usize); return }; m.prog = p; m.reference = w.clone(); m.q = w.clone(); m.undo.clear(); } self.send_all(); { let b = self.m().bank.name.clone(); let mut u = self.ui(); u.cur = p; u.bank = b; } self.tell_all(); }
    pub fn open_bank(&self, name: &str, p: usize) { if let Some(b) = store::bank(name) { self.m().bank = b; self.program(p); } }
    pub fn load_patch(&self, w: Prog, undo: bool) { { let mut m = self.m(); if undo { let old = m.q.clone(); m.undo.push(old); if m.undo.len() > 32 { m.undo.remove(0); } } m.q = w; } self.send_all(); self.tell_all(); }
    pub fn set_opt(&self, i: usize, v: i32) { let old = self.settings(); { let mut m = self.m(); let v = v.clamp(0, OPT[i].1); if m.opt[i] == v { return; } m.opt[i] = v; } self.use_opts(Some(old)); }
    fn use_opts(&self, old: Option<Settings>) {
        let o = self.m().opt; let s = self.settings(); self.sh.set_polyphony(if o[0] == 1 { PolyphonyMode::X4 } else { PolyphonyMode::Off }); self.sh.set_seq_mode(SeqMode::from_u8(o[8] as u8)); self.sh.host_sync.store(s.host_sync, Release); run_ahead();
        if old.is_none_or(|x| x.needs_restart(&s)) { self.sh.send(Control::Restart(Box::new(s))); self.send_all(); } else { self.sh.send(Control::Gate(s.gate)); self.sh.send(Control::Main(be::MAIN_MIDI_CLOCK, if s.host_sync { 2 } else { 0 })); }
    }
    pub fn restart(&self) { self.since.store(0, Relaxed); let s = self.settings(); self.sh.send(Control::Restart(Box::new(s))); self.send_all(); }
    /// The latest `n` samples (left, right), oldest first.
    pub fn tap(&self, out: &mut [(f32, f32)]) { let r = self.wpos.load(Acquire); let n = out.len() as u64; for (i, o) in out.iter_mut().enumerate() { let v = self.ring[((r.wrapping_sub(n).wrapping_add(i as u64)) % RING as u64) as usize].load(Relaxed); *o = (f32::from_bits(v as u32), f32::from_bits((v >> 32) as u32)); } }
    /// Samples waiting for MPC (48 kHz).
    pub fn ready(&self) -> usize { unsafe { (*self.host.get()).engine.as_ref().map_or(0, |e| e.audio.slots()) } }
    fn text(&self, k: usize) -> String { let v = self.m().get(k); show(k, v) }
    fn state(&self) -> String {
        let hex = |w: &Prog| w.p.iter().map(|x| format!("{x:02x}")).collect::<String>(); let m = self.m();
        format!("BLUE-EVOLVER 1\np {}\nf {}\nname {}\nref {}\nreff {}\nrefname {}\nopt {}\nprog {}\nbank {}\n", hex(&m.q), m.q.f, m.q.name, hex(&m.reference), m.reference.f, m.reference.name, m.opt.map(|x| x.to_string()).join(" "), m.prog, m.bank.name)
    }
    fn restore(&self, t: &str) {
        fn un(s: &str) -> Option<[u8; 192]> { let v: Vec<u8> = s.as_bytes().chunks_exact(2).filter_map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect(); v.try_into().ok() }
        if !t.starts_with("BLUE-EVOLVER ") { return; } let old = self.settings(); let mut bank = None; { let mut m = self.m();
            for l in t.lines() { let (k, v) = l.split_once(' ').unwrap_or((l, "")); let f = v.parse::<u8>().unwrap_or(0).min(11); match k { "p" => if let Some(p) = un(v) { m.q.p = p; }, "ref" => if let Some(p) = un(v) { m.reference.p = p; }, "f" => m.q.f = f, "reff" => m.reference.f = f, "name" => m.q.name = v.into(), "refname" => m.reference.name = v.into(), "prog" => m.prog = v.parse().unwrap_or(0).min(511), "bank" => bank = Some(v.to_string()), "opt" => for (i, x) in v.split(' ').enumerate().take(9) { m.opt[i] = x.parse().unwrap_or(OPT[i].2).clamp(0, OPT[i].1); }, _ => {} } }
            if let Some(b) = bank.as_deref().and_then(store::bank) { m.bank = b; } }
        let (n, p) = { let m = self.m(); (m.bank.name.clone(), m.prog) }; { let mut u = self.ui(); u.bank = n; u.cur = p; } self.use_opts(Some(old)); self.send_all(); self.tell_all();
    }
}
/// A value as the knobs show it: Bluebox's own texts, the long ones shortened to fit a knob at the pages' text size.
pub fn show(k: usize, v: i32) -> String {
    use table::Fmt::*; if !PRM[k].opts.is_empty() { return PRM[k].opts[v.clamp(0, PRM[k].opts.len() as i32 - 1) as usize].into(); } if (S0..MODEL).contains(&k) { return table::format(Step, v); } if !(P0..S0).contains(&k) { return v.to_string(); }
    let f = table::PROGRAM[k - P0].fmt; match f { AnalogShape => match v { 0 => "SAW".into(), 1 => "TRI".into(), 2 => "S+T".into(), _ => format!("PW{}", v - 3) }, Wave => format!("#{:03}", v + 1), Glide => match v { ..=100 => v.to_string(), 200.. => "OFF".into(), _ => format!("F{}", v - 100) }, InOut => if v < 100 { format!("O {v}") } else { format!("I {}", v - 100) }, LfoFreq => match v { ..=150 => v.to_string(), 151..=155 => format!("1/{}", 1 << (156 - v)), _ => format!("x{}", 1 << (v - 156).min(4)) }, _ => table::format(f, v) }
}

// ---------------------------------------------------------------- the machine
/// The fast cores that are free for us: MPC keeps "Audio Processing" on the last one (open-mpc wrapper/fast_cores.h).
fn cores() -> Vec<usize> { let f: Vec<i64> = (0..64).map_while(|n| std::fs::read_to_string(format!("/sys/devices/system/cpu/cpu{n}/cpufreq/cpuinfo_max_freq")).ok()).map(|s| s.trim().parse().unwrap_or(0)).collect(); let best = f.iter().copied().max().unwrap_or(0); let mut v: Vec<usize> = (0..f.len()).filter(|&i| f[i] == best).collect(); if v.len() == f.len() { return vec![]; } if v.len() >= 3 { v.pop(); } v }
/// Every sound thread starts with this: below MPC's own audio threads (round robin, 20), above everything ordinary.
fn sound_class() {
    let c = cores(); if !c.is_empty() { unsafe { let mut s: libc::cpu_set_t = std::mem::zeroed(); for i in &c { libc::CPU_SET(*i, &mut s); } libc::sched_setaffinity(0, size_of::<libc::cpu_set_t>(), &s); } }
    let p = libc::sched_param { sched_priority: 12 }; let rt = unsafe { libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &p) == 0 }; log(&format!("sound thread {}: cores {c:?}, real-time {rt}", std::thread::current().name().unwrap_or("?")));
}
/// Whether a page of memory can be written and then run here: Bluebox translates the emulated chips' programs to native code.
fn can_run_new_code() -> bool { if std::env::var_os("BLUE_NO_NATIVE").is_some() { return false; } unsafe { let p = libc::mmap(std::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0); if p == libc::MAP_FAILED { return false; } *(p as *mut u32) = 0xD65F_03C0; let ok = libc::mprotect(p, 4096, libc::PROT_READ | libc::PROT_EXEC) == 0; libc::munmap(p, 4096); ok } }
/// How far ahead the sound is made: MPC's block and a little more. Four voices get longer.
fn run_ahead() { let g = reg(); let b = g.iter().map(|i| i.block.load(Relaxed)).max().unwrap_or(128).max(128); let four = g.iter().any(|i| i.sh.polyphony() != PolyphonyMode::Off); drop(g); let n = (b as f64 * be::CODEC_RATE / 44_100.0) as u64 + if four { 640 } else { 448 }; be::RUN_AHEAD.store(n.next_multiple_of(64).min(be::LATENCY_MAX), Relaxed); }

// ---------------------------------------------------------------- the wrapper's calls
#[repr(C)] pub struct Api { create: extern "C" fn(*const c_char) -> *mut c_void, destroy: extern "C" fn(*mut c_void), midi: extern "C" fn(*mut c_void, *const u8, c_int), set: extern "C" fn(*mut c_void, *const c_char, *const c_char), get: extern "C" fn(*mut c_void, *const c_char, *mut c_char, c_int) -> c_int, render: extern "C" fn(*mut c_void, *mut i16, c_int), process: *const c_void, song: extern "C" fn(*mut c_void, f64, f64, c_int, c_int) }
unsafe impl Sync for Api {}
static API: Api = Api { create, destroy, midi: midi_in, set: set_param, get: get_param, render, process: std::ptr::null(), song };
#[unsafe(no_mangle)] pub extern "C" fn mpc_engine() -> *const Api { &API }
unsafe extern "C" { fn screen_start(); fn screen_stop(); }
fn me<'a>(p: *mut c_void) -> &'a Arc<Inst> { unsafe { &*(p as *const Arc<Inst>) } }
fn cs<'a>(p: *const c_char) -> &'a str { unsafe { CStr::from_ptr(p) }.to_str().unwrap_or("") }
fn find(k: &str) -> Option<usize> { static T: std::sync::OnceLock<std::collections::HashMap<&'static str, usize>> = std::sync::OnceLock::new(); T.get_or_init(|| PRM.iter().enumerate().map(|(i, p)| (p.key, i)).collect()).get(k).copied() }

extern "C" fn create(d: *const c_char) -> *mut c_void {
    store::open(std::path::Path::new(if d.is_null() { "." } else { cs(d) })); static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| { let _ = bluebox_board::pipeline::PROMOTE.set(sound_class); let n = can_run_new_code(); be::NATIVE.store(n, Relaxed); be::SPREAD.store(store::setting("spread").as_deref() == Some("1"), Relaxed); log(&format!("BLUE-EVOLVER {VERSION}, native code {n}, spread {}", be::SPREAD.load(Relaxed))); });
    let s = Arc::new(Inst::new()); { let mut g = reg(); let id = (0..8).find(|i| !g.iter().any(|x| x.id.load(Relaxed) == *i)).unwrap_or(-1); s.id.store(id, Relaxed); g.push(s.clone()); } run_ahead();
    s.sh.host_sync.store(true, Release); let p = s.m().q.p; unsafe { (*s.host.get()).engine = Some(Engine::start(s.sh.clone(), s.settings(), p)); screen_start(); } Box::into_raw(Box::new(s)) as *mut c_void
}
extern "C" fn destroy(p: *mut c_void) {
    let s = unsafe { *Box::from_raw(p as *mut Arc<Inst>) }; let last = { let mut g = reg(); g.retain(|x| !Arc::ptr_eq(x, &s)); g.is_empty() }; if last { unsafe { screen_stop() }; } unsafe { (*s.host.get()).engine = None; }
}
extern "C" fn midi_in(p: *mut c_void, m: *const u8, n: c_int) {
    let s = me(p); if n < 1 { return; } let mut b = [0u8; 3]; for i in 0..(n as usize).min(3) { b[i] = unsafe { *m.add(i) }; } if b[0] < 0x80 || b[0] >= 0xF0 { return; } let want = s.m().opt[5]; if want != 0 && want != i32::from(b[0] & 15) + 1 { return; }
    if b[0] & 0xF0 == 0xC0 { s.program(usize::from(b[1])); return; } if b[0] & 0xF0 == 0xB0 && b[1] == 7 { s.set(P0 + 31, i32::from(b[2]) * 100 / 127, true); return; }
    let mut q = s.midi.lock().unwrap_or_else(|e| e.into_inner()); if q.len() < 256 { q.push(b); }
}
extern "C" fn set_param(p: *mut c_void, k: *const c_char, v: *const c_char) {
    let (s, key, val) = (me(p), cs(k), cs(v)); if key == "state" { s.restore(val); return; } let Some(k) = find(key) else { return }; let x: f32 = val.parse().unwrap_or(0.0);
    if k == K::inst as usize || k == K::view as usize { s.tell(k); return; }
    if k == K::wheel as usize { let n = (x * 100.0) as i32; let d = n - s.wheel.swap(n, Relaxed); if d != 0 && d.abs() < 4000 && s.fingers.load(Relaxed) <= 0 { s.wheel_acc.fetch_add(d, Relaxed); } if !(1500..=8500).contains(&n) { s.wheel.store(5000, Relaxed); s.tell(k); } return; }
    s.set(k, x.round() as i32, false);
}
fn put(b: *mut c_char, n: c_int, s: &str) -> c_int { if s.len() as c_int >= n { return 0; } unsafe { std::ptr::copy_nonoverlapping(s.as_ptr() as *const c_char, b, s.len()); *b.add(s.len()) = 0; } s.len() as c_int }
extern "C" fn get_param(p: *mut c_void, k: *const c_char, b: *mut c_char, n: c_int) -> c_int {
    let (s, key) = (me(p), cs(k));
    if key == "state_size" { let t = s.state(); let l = t.len(); *s.state.lock().unwrap() = Some(t); return put(b, n, &l.to_string()); }
    if key == "state" { let t = s.state.lock().unwrap().take().unwrap_or_else(|| s.state()); return put(b, n, &t); }
    if let Some(i) = key.strip_prefix("preset:") { let i: usize = i.parse().unwrap_or(0); let t = s.m().bank.singles.get(i).map(Prog::label); return put(b, n, &t.unwrap_or_else(|| "-".into())); }
    let (key, disp) = key.strip_suffix("_display").map_or((key, false), |k| (k, true)); let Some(k) = find(key) else { return 0 };
    if k == K::inst as usize { return if disp { 0 } else { put(b, n, &s.id.load(Relaxed).max(0).to_string()) }; }
    if k == K::view as usize { return if disp { 0 } else { put(b, n, if s.ui().ov.is_some() { "1" } else { "0" }) }; }
    if k == K::wheel as usize { return if disp { put(b, n, "LIST") } else { put(b, n, &format!("{}", s.wheel.load(Relaxed) as f32 / 100.0)) }; }
    if disp { let t = if k == K::preset as usize { s.m().name() } else { s.text(k) }; return put(b, n, &t); } let v = s.m().get(k); put(b, n, &v.to_string())
}
extern "C" fn song(p: *mut c_void, ppq: f64, bpm: f64, playing: c_int, frames: c_int) { let s = me(p); s.report.store(6, Relaxed); s.song[0].store(ppq.to_bits(), Relaxed); s.song[1].store(bpm.to_bits(), Relaxed); s.playing.store(playing != 0, Relaxed); let f = frames.max(1) as usize; if s.block.swap(f, Relaxed) != f { let s = s.clone(); job(move || { let _ = &s; run_ahead(); }); } }
extern "C" fn render(p: *mut c_void, out: *mut i16, n: c_int) {
    let s = me(p); let n = n as usize; let o = unsafe { std::slice::from_raw_parts_mut(out, n * 2) }; let h = unsafe { &mut *s.host.get() };
    let (ppq, bpm) = (f64::from_bits(s.song[0].load(Relaxed)), f64::from_bits(s.song[1].load(Relaxed))); let tempo = (bpm.is_finite() && bpm > 0.0).then_some(bpm); let play = s.playing.load(Relaxed) && tempo.is_some(); let mode = s.sh.seq_mode(); let sync = s.sh.host_sync.load(Relaxed);
    s.sh.host_bpm_milli.store(tempo.map_or(0, |b| (b * 1000.0).min(999_000.0) as u32), Relaxed); let plan = h.begin_block_transport(sync, mode, play, tempo, (ppq >= 0.0).then_some(ppq));
    { let mut q = s.midi.lock().unwrap_or_else(|e| e.into_inner()); let mut b = SameTickMidi::new(); for m in q.drain(..) { if b.len == b.events.len() { h.flush_midi_batch(&b, sync, mode); b.clear(); } let l = if matches!(m[0] & 0xF0, 0xC0 | 0xD0) { 2 } else { 3 }; b.push(0, &m[..l]); } if b.len > 0 { h.flush_midi_batch(&b, sync, mode); } }
    h.advance_clock(&plan, 0, n); if let Some(b) = tempo { if ppq >= 0.0 { s.song[0].store((ppq + if play { n as f64 * b / 60.0 / 44_100.0 } else { 0.0 }).to_bits(), Relaxed); } }
    let Host { resampler, engine, shared, .. } = h; let mut w = s.wpos.load(Relaxed);
    for f in o.chunks_exact_mut(2) { let v = resampler.next_frame(|| bluebox::host::pull_sample(engine.as_mut(), shared, false)); f[0] = (v[0].clamp(-1.0, 1.0) * 32767.0).round() as i16; f[1] = (v[1].clamp(-1.0, 1.0) * 32767.0).round() as i16; s.ring[(w % RING as u64) as usize].store(u64::from(v[0].to_bits()) | u64::from(v[1].to_bits()) << 32, Relaxed); w += 1; }
    s.wpos.store(w, Release); if let Some(e) = engine { e.wake(); } watch(s, n as u64);
}
/// Too slow on one core for a mono voice? Then its stages go onto threads of their own from now on (Bluebox's way), and that is remembered.
fn watch(s: &Arc<Inst>, n: u64) {
    if s.sh.status() != Status::Running { s.since.store(0, Relaxed); return; } let t = s.since.fetch_add(n, Relaxed) + n; if t < 44_100 * 6 || t >= 44_100 * 6 + n { return; } let v = s.sh.speed_milli.load(Relaxed); let (sp, four) = (be::SPREAD.load(Relaxed), s.sh.polyphony() != PolyphonyMode::Off);
    let s = s.clone(); job(move || { log(&format!("speed {}% of real time, {} late, spread {sp}, four voices {four}, run-ahead {}", v / 10, s.sh.dropouts.load(Relaxed), be::latency())); if v > 0 && v < 1250 && !sp && !four && std::env::var_os("BLUE_NO_SPREAD").is_none() { be::SPREAD.store(true, Relaxed); store::set_setting("spread", "1"); for i in reg().iter() { i.restart(); } } });
}
#[unsafe(no_mangle)] pub extern "C" fn mpc_engine_changed(p: *mut c_void, key: *mut c_char, len: c_int) -> c_int {
    let s = me(p); if s.report.load(Relaxed) <= 0 { return 0; } for k in 0..N { if s.changed[k].load(Relaxed) != 0 && s.changed[k].swap(0, Relaxed) != 0 { s.report.fetch_sub(1, Relaxed); put(key, len, PRM[k].key); return 1; } } 0
}
pub fn os_changed() { for i in reg().iter() { i.restart(); } }
