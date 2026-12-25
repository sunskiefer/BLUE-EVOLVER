//! Preset banks and the OS on disk. Everything the user has is in `user/` of the plugin's data folder:
//! `main.hex`, `dsp.syx`, `banks/<name>.syx` (plain program dumps, so they also load on the instrument) and `export/`.
use bluebox::{banks as bb, engine as be, os_files::{self, Fit, Kind}, table};
use std::fs; use std::path::{Path, PathBuf}; use std::sync::{Arc, Mutex, MutexGuard, atomic::{AtomicU32, Ordering::*}};

/// A program: the instrument's 192 settings, Bluebox's filter model and a name.
#[derive(Clone, Debug, PartialEq, Eq)] pub struct Prog { pub p: [u8; 192], pub f: u8, pub name: String }
impl Prog { pub fn plain() -> Self { Self { p: table::init_program(), f: 0, name: "Init".into() } }
    /// Programs without a name (the desktop's factory file has none) are described, as Bluebox does.
    pub fn label(&self) -> String { if !self.name.is_empty() { return self.name.clone(); } let p = &self.p; let (a, d) = (p[3].max(p[7]) > 0, p[11].max(p[15]) > 0); let s = match (a, d) { (true, true) => "ANA+DIG", (true, false) => "ANALOG", (false, true) => "DIGITAL", _ => "NOISE/EXT" }; let seq = (0..4).any(|t| p[56 + t] != 0 && p[128 + t * 16..144 + t * 16].iter().any(|v| *v != 0 && *v < 101)); format!("{s}{}", if seq { " SEQ" } else { "" }) } }
#[derive(Clone, Default)] pub struct Bank { pub name: String, pub file: Option<PathBuf>, pub singles: Vec<Prog> }
#[derive(Default)] pub struct Lib { pub dir: PathBuf, pub banks: Vec<Arc<Bank>>, pub main: Option<Fit>, pub dsp: Option<Fit>, pub ready: bool }
static LIB: Mutex<Option<Lib>> = Mutex::new(None);
/// Counts up when the OS or the banks change: every instance looks.
pub static OS_REV: AtomicU32 = AtomicU32::new(0); pub static BANK_REV: AtomicU32 = AtomicU32::new(0);
pub const MINE: &str = "MY PRESETS"; pub const OURS: &str = "BLUE-EVOLVER"; pub const FULL: usize = 512;
static BUILTIN: &[u8] = include_bytes!("../../art/blue-bank.syx");

pub struct LibG(MutexGuard<'static, Option<Lib>>);
impl std::ops::Deref for LibG { type Target = Lib; fn deref(&self) -> &Lib { self.0.as_ref().unwrap() } } impl std::ops::DerefMut for LibG { fn deref_mut(&mut self) -> &mut Lib { self.0.as_mut().unwrap() } }
pub fn lib() -> LibG { let mut g = LIB.lock().unwrap_or_else(|e| e.into_inner()); if g.is_none() { *g = Some(Lib::default()); } LibG(g) }

/// A bank as program dumps and name messages. The filter model goes in a message of its own (manufacturer 7D, "BE"), which the instrument ignores.
pub fn dump(v: &[Prog]) -> Vec<u8> { let mut o = vec![]; for (i, q) in v.iter().enumerate().take(FULL) { let (b, n) = ((i / 128) as u8, (i % 128) as u8); o.extend(be::program_dump_message(b, n, &q.p)); if !q.name.is_empty() { o.extend(be::program_name_message(b, n, &q.name)); } if q.f != 0 { o.extend([0xF0, 0x7D, 0x42, 0x45, b, n, q.f, 0xF7]); } } o }
fn write(p: &Path, d: &[u8]) -> Result<(), String> { if let Some(f) = p.parent() { fs::create_dir_all(f).map_err(|e| e.to_string())?; } let t = p.with_extension("new"); fs::write(&t, d).and_then(|()| fs::File::open(&t)?.sync_all()).and_then(|()| fs::rename(&t, p)).map_err(|e| e.to_string()) }

pub enum Found { Os(Kind, Fit), Bank(Vec<Prog>), One(Prog) }
/// What a file holds, by its content: names and endings don't matter (a phone may add one).
pub fn look(d: &[u8]) -> Option<Found> {
    match os_files::classify(d) { Some(k @ (Kind::Main | Kind::Dsp)) => return Some(Found::Os(k, os_files::fit(k, d))), _ => {} }
    let c = bb::parse(d); let model = |b: u8, n: u8| d.windows(8).find(|m| m[..6] == [0xF0, 0x7D, 0x42, 0x45, b, n] && m[7] == 0xF7).map_or(0, |m| m[6].min(11));
    let mut v: Vec<Prog> = c.programs.iter().map(|x| Prog { p: clean_p(x.params), f: model(x.bank, x.prog), name: x.name.clone().unwrap_or_default() }).collect();
    match (v.len(), c.edit_buffer) { (0, Some(p)) => Some(Found::One(Prog { p: clean_p(p), f: 0, name: String::new() })), (0, None) => None, (1, _) => Some(Found::One(v.remove(0))), _ => { v.truncate(FULL); Some(Found::Bank(v)) } }
}
fn clean_p(mut p: [u8; 192]) -> [u8; 192] { for (v, s) in p.iter_mut().zip(table::PROGRAM.iter()) { *v = (*v).clamp(s.min, s.max); } for (i, v) in p[128..].iter_mut().enumerate() { *v = (*v).min(if i < 16 { 102 } else { 101 }); } p }
/// The files in a zip (stored or deflated).
fn unzip(d: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    if !d.starts_with(b"PK\x03\x04") { return None; } let u16_ = |i: usize| d.get(i..i + 2).map(|b| usize::from(u16::from_le_bytes([b[0], b[1]]))); let u32_ = |i: usize| d.get(i..i + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let e = (0..=d.len().checked_sub(22)?).rev().take(66_000).find(|&i| d[i..].starts_with(b"PK\x05\x06"))?; let (n, mut c) = (u16_(e + 10)?, u32_(e + 16)?); let mut out = vec![];
    for _ in 0..n.min(2000) { if !d.get(c..)?.starts_with(b"PK\x01\x02") { break; } let (how, cs, us, nl, xl, kl, at) = (u16_(c + 10)?, u32_(c + 20)?, u32_(c + 24)?, u16_(c + 28)?, u16_(c + 30)?, u16_(c + 32)?, u32_(c + 42)?); let name = String::from_utf8_lossy(d.get(c + 46..c + 46 + nl)?).to_string(); c += 46 + nl + xl + kl;
        if name.ends_with('/') || name.contains("__MACOSX") || us > 8 << 20 { continue; } let s = at + 30 + u16_(at + 26)? + u16_(at + 28)?; let raw = d.get(s..s + cs)?; let v = match how { 0 => raw.to_vec(), 8 => match miniz_oxide::inflate::decompress_to_vec_with_limit(raw, 8 << 20) { Ok(v) => v, Err(_) => continue }, _ => continue }; out.push((name, v)); }
    Some(out)
}
fn clean(s: &str) -> String { let t: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || " -".contains(c) { c } else { ' ' }).collect(); let t = t.split_whitespace().collect::<Vec<_>>().join(" "); if t.is_empty() { "BANK".into() } else { t.chars().take(24).collect::<String>().trim().into() } }
fn free_name(l: &Lib, n: &str) -> String { let mut k = 1; loop { let t = if k == 1 { n.to_string() } else { format!("{n} {k}") }; if !l.banks.iter().any(|b| b.name.eq_ignore_ascii_case(&t)) { return t; } k += 1; } }
fn save(l: &mut Lib, i: usize) -> Result<(), String> { let b = &l.banks[i]; let p = b.file.clone().unwrap_or_else(|| l.dir.join("banks").join(format!("{}.syx", b.name))); write(&p, &dump(&b.singles))?; Arc::make_mut(&mut l.banks[i]).file = Some(p); BANK_REV.fetch_add(1, SeqCst); Ok(()) }
fn sort(l: &mut Lib) { l.banks[1..].sort_by_key(|b| (!b.name.starts_with(MINE), b.name.to_lowercase())); }
fn stem(n: &str) -> String { let f = n.rsplit('/').next().unwrap_or(n); let mut s = f; for _ in 0..3 { let l = s.to_lowercase(); if let Some(x) = [".syx", ".rtx", ".mid", ".hex", ".zip", ".txt"].iter().find(|x| l.ends_with(**x)) { s = &s[..s.len() - x.len()]; } else { break; } } s.to_string() }

const NOTHING: &str = "NOTHING FOR BLUE-EVOLVER IN THIS FILE"; pub const OURFILES: [&str; 6] = ["main.hex", "dsp.syx", "README.txt", "blue-evolver.log", "settings.txt", "imported.txt"];
/// Reads everything once per process. Files dropped loose into `user/` are imported.
pub fn open(data: &Path) {
    let mut l = lib(); if l.ready { return; } l.ready = true; l.dir = data.join("user"); let dir = l.dir.clone(); let _ = fs::create_dir_all(dir.join("banks"));
    let ours = match look(BUILTIN) { Some(Found::Bank(v)) => v, _ => vec![Prog::plain()] }; l.banks.push(Arc::new(Bank { name: OURS.into(), file: None, singles: ours }));
    let mut fs_: Vec<_> = fs::read_dir(dir.join("banks")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "syx")).collect(); fs_.sort();
    for p in fs_ { let n = p.file_stem().unwrap_or_default().to_string_lossy().to_string(); if let Ok(d) = fs::read(&p) { let v = match look(&d) { Some(Found::Bank(v)) => v, Some(Found::One(v)) => vec![v], _ => continue }; l.banks.push(Arc::new(Bank { name: n, file: Some(p), singles: v })); } }
    sort(&mut l); for (k, n) in [(Kind::Main, "main.hex"), (Kind::Dsp, "dsp.syx")] { if let Ok(d) = fs::read(dir.join(n)) { if let Some(Found::Os(kk, f)) = look(&d) { if kk == k && f != Fit::Wrong { if k == Kind::Main { l.main = Some(f); } else { l.dsp = Some(f); } } } } }
    OS_REV.fetch_add(1, SeqCst); BANK_REV.fetch_add(1, SeqCst); drop(l);
    let mut loose: Vec<_> = fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && !OURFILES.contains(&p.file_name().unwrap_or_default().to_string_lossy().as_ref())).collect(); loose.sort();
    let had = fs::read_to_string(dir.join("imported.txt")).unwrap_or_default(); let mut now = had.clone();
    for p in loose { let key = format!("{}:{}", p.file_name().unwrap_or_default().to_string_lossy(), fs::metadata(&p).map_or(0, |m| m.len())); if had.lines().any(|x| x == key) { continue; } if import(&p).is_ok() { now += &key; now.push('\n'); } }
    if now != had { let _ = write(&dir.join("imported.txt"), now.as_bytes()); }
}
/// Takes whatever `p` holds, zips included. Returns what to tell the user.
pub fn import(p: &Path) -> Result<String, String> {
    if fs::metadata(p).map_err(|e| e.to_string())?.len() > 64 << 20 { return Err("THE FILE IS TOO BIG".into()); }
    let d = fs::read(p).map_err(|e| e.to_string())?; let name = p.file_name().unwrap_or_default().to_string_lossy().to_string(); let files = unzip(&d).unwrap_or_else(|| vec![(name, d)]); let (mut say, mut os, mut wrong) = (vec![], false, false);
    for (n, d) in files { match look(&d) {
        Some(Found::Os(_, Fit::Wrong)) => wrong = true,
        Some(Found::Os(k, f)) => { let mut l = lib(); let dir = l.dir.clone(); if k == Kind::Main { write(&dir.join("main.hex"), &d)?; l.main = Some(f); } else { write(&dir.join("dsp.syx"), &d)?; l.dsp = Some(f); } os = true; }
        Some(Found::Bank(v)) => { let mut l = lib(); let n = free_name(&l, &clean(&stem(&n))); say.push(format!("{n}: {} PROGRAMS", v.len())); l.banks.push(Arc::new(Bank { name: n, file: None, singles: v })); let i = l.banks.len() - 1; save(&mut l, i)?; sort(&mut l); }
        Some(Found::One(q)) => { let (b, i) = add(&q)?; say.push(format!("{} IS NOW {b} {:03}", q.label(), i + 1)); } None => {} } }
    if os { OS_REV.fetch_add(1, SeqCst); let l = lib(); say.insert(0, match (l.main.is_some(), l.dsp.is_some()) { (true, true) => "OS FILES READY", (true, false) => "STILL MISSING: DSP OS (Evolver_DSP_3.5.syx)", _ => "STILL MISSING: MAIN OS (Evolver_Main_3.0.hex)" }.into()); }
    else if wrong && say.is_empty() { return Err("DSP OS 3.4 IS FOR EARLY HARDWARE: CHOOSE 3.5".into()); }
    if say.is_empty() { Err(NOTHING.into()) } else { say.truncate(3); Ok(say.join(" - ")) }
}
/// Adds a program to the user's own bank; a full one gets a successor. Returns the bank and slot.
pub fn add(w: &Prog) -> Result<(String, usize), String> {
    let mut l = lib(); let i = l.banks.iter().position(|b| b.name.starts_with(MINE) && b.singles.len() < FULL); let i = match i { Some(i) => i, None => { let n = free_name(&l, MINE); l.banks.push(Arc::new(Bank { name: n, ..Bank::default() })); l.banks.len() - 1 } };
    let b = Arc::make_mut(&mut l.banks[i]); b.singles.push(w.clone()); let r = (b.name.clone(), b.singles.len() - 1); save(&mut l, i)?; sort(&mut l); Ok(r)
}
pub fn replace(bank: &str, slot: usize, w: &Prog) -> Result<(), String> { let mut l = lib(); let i = l.banks.iter().position(|b| b.name == bank && b.file.is_some()).ok_or("THIS BANK CAN'T BE CHANGED")?; let b = Arc::make_mut(&mut l.banks[i]); *b.singles.get_mut(slot).ok_or("NO SUCH PRESET")? = w.clone(); save(&mut l, i) }
pub fn delete(bank: &str) -> Result<(), String> { let mut l = lib(); let i = l.banks.iter().position(|b| b.name == bank && b.file.is_some()).ok_or("THIS BANK STAYS")?; if let Some(f) = &l.banks[i].file { fs::remove_file(f).map_err(|e| e.to_string())?; } l.banks.remove(i); BANK_REV.fetch_add(1, SeqCst); Ok(()) }
/// One sound as a file. `real`: for an Evolver, as its edit buffer, without what only Bluebox has.
pub fn export_single(w: &Prog, real: bool) -> Result<String, String> { let d = lib().dir.join("export"); let n = clean(&w.label()); if real { let (p, k) = table::for_hardware(&w.p); write(&d.join(format!("{n} for Evolver.syx")), &be::program_message(&p))?; return Ok(format!("SAVED user/export/{n} for Evolver.syx{}", if k > 0 { format!(" ({k} ROUTINGS OFF)") } else { String::new() })); } write(&d.join(format!("{n}.syx")), &dump(std::slice::from_ref(w)))?; Ok(format!("SAVED user/export/{n}.syx")) }
pub fn bank(name: &str) -> Option<Arc<Bank>> { lib().banks.iter().find(|b| b.name == name).cloned() }
pub fn setting(k: &str) -> Option<String> { let d = lib().dir.clone(); fs::read_to_string(d.join("settings.txt")).ok()?.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(' ').map(String::from)) }
pub fn set_setting(k: &str, v: &str) { let d = lib().dir.clone(); let t = fs::read_to_string(d.join("settings.txt")).unwrap_or_default(); let mut o: Vec<String> = t.lines().filter(|l| l.split(' ').next() != Some(k)).map(String::from).collect(); o.push(format!("{k} {v}")); let _ = write(&d.join("settings.txt"), (o.join("\n") + "\n").as_bytes()); }

/// Drives: the machine's own storage and whatever is plugged in.
pub fn drives() -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = vec![]; let mut seen = vec![]; let mut add = |n: &str, p: &str| { let Ok(r) = fs::canonicalize(p) else { return false }; if !r.is_dir() || seen.contains(&r) { return false; } seen.push(r); let mut l = n.to_string(); let mut k = 2; while out.iter().any(|x| x.0 == l) { l = format!("{n} {k}"); k += 1; } out.push((l, p.into())); true };
    if let Ok(e) = std::env::var("BLUE_TEST_DRIVES") { add("INTERNAL", &e); return out; }
    let _ = add("INTERNAL", "/nvme") || add("INTERNAL", "/sdcard") || add("INTERNAL", "/media/az01-internal");
    for l in fs::read_to_string("/proc/mounts").unwrap_or_default().lines() { let f: Vec<_> = l.split(' ').collect(); if f.len() > 2 && ["vfat", "exfat", "ntfs", "ntfs3", "fuseblk", "ext4", "ext3", "ext2", "f2fs", "hfsplus"].contains(&f[2]) && ["/media", "/mnt", "/run/media", "/sdcard", "/storage", "/nvme"].iter().any(|a| f[1].starts_with(a)) { let p = f[1].replace("\\040", " "); let n = p.rsplit('/').next().unwrap_or("DRIVE").to_string(); add(&n, &p); } }
    out
}
