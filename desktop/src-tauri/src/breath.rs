// «Fiato corto» (docs/RISORSE.md): the apps, processes and services that eat CPU or memory.
// Two samples a few seconds apart (20 s by default), robust statistics on the user's own apps
// (median, MAD, robust z) and the rules of docs/RISORSE.md §4. What to close, stop or keep from
// starting is taken from a registry by id: the page never names a process or a service itself.
use crate::scan::{self, m, Reporter};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

const MB: f64 = 1_048_576.0;
/// 👻: a development runtime still running after this many seconds (12 h).
pub const GHOST_AGE: f64 = 12.0 * 3600.0;

// ───────────────────────── statistics (pure) ─────────────────────────

/// Iglewicz and Hoaglin's limit for outliers.
pub const Z_LIMIT: f64 = 3.5;

pub fn median(v: &[f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s: Vec<f64> = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = s.len();
    if n % 2 == 1 { s[n / 2] } else { (s[n / 2 - 1] + s[n / 2]) / 2.0 }
}

/// Median absolute deviation.
pub fn mad(v: &[f64], med: f64) -> f64 {
    let d: Vec<f64> = v.iter().map(|x| (x - med).abs()).collect();
    median(&d)
}

/// Median and MAD of a quantity on this machine; `floor` is the smallest MAD used.
#[derive(Clone, Copy, Debug, Default)]
pub struct Robust {
    pub med: f64,
    pub mad: f64,
    pub floor: f64,
}

impl Robust {
    pub fn of(v: &[f64], floor: f64) -> Self {
        let med = median(v);
        Robust { med, mad: mad(v, med), floor }
    }
    /// z = (x − median) / (1.4826 · MAD)
    pub fn z(&self, x: f64) -> f64 {
        (x - self.med) / (1.4826 * self.mad.max(self.floor))
    }
}

/// What is measured for a process or an app (docs/RISORSE.md §1).
#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    /// E: seconds since it started (the oldest process of the app)
    pub e: f64,
    /// L: CPU over its whole life, % of one core
    pub l: f64,
    /// false when the CPU time could not be read (L is then 0 for the rules)
    pub l_known: bool,
    /// W: CPU in the observation window, % of one core
    pub w: f64,
    /// M: real memory at the end of the window, bytes
    pub m: f64,
    /// G: memory growth in the window, bytes
    pub g: f64,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Z {
    pub w: f64,
    pub l: f64,
    pub m: f64,
}

/// The machine's normal, from the user's apps (system ones left out).
#[derive(Clone, Copy, Debug, Default)]
pub struct Baseline {
    pub w: Robust,
    pub l: Robust,
    pub m: Robust,
}

fn log_mem(m: f64) -> f64 {
    m.max(1.0).log10()
}

impl Baseline {
    pub fn of(user: &[Metrics]) -> Self {
        let w: Vec<f64> = user.iter().map(|x| x.w).collect();
        let l: Vec<f64> = user.iter().filter(|x| x.l_known).map(|x| x.l).collect();
        let mm: Vec<f64> = user.iter().map(|x| log_mem(x.m)).collect();
        Baseline { w: Robust::of(&w, 0.5), l: Robust::of(&l, 0.5), m: Robust::of(&mm, 0.05) }
    }
    pub fn z(&self, x: &Metrics) -> Z {
        Z { w: self.w.z(x.w), l: if x.l_known { self.l.z(x.l) } else { 0.0 }, m: self.m.z(log_mem(x.m)) }
    }
}

/// Facts about an app that the rules need besides the numbers.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
    /// of the system or of another user: explained, never acted on
    pub system: bool,
    /// node, python, ruby, java…
    pub dev_runtime: bool,
    pub has_window: bool,
    /// its parent is gone (adopted by init or by the user's service manager)
    pub parent_dead: bool,
    pub listening: bool,
    /// it starts by itself (login item, Run key, enabled service)
    pub startup: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// total RAM, bytes
    pub ram: f64,
    /// 👻 age, seconds
    pub ghost_age: f64,
}

/// The labels of docs/RISORSE.md §4: "cpu" 🔥, "mem" 🐘, "grow" 📈, "ghost" 👻, "startup" 🔁, "system" 🛡️.
pub fn flags(x: &Metrics, z: &Z, f: &Facts, lim: &Limits) -> Vec<&'static str> {
    let mut out = vec![];
    let l = if x.l_known { x.l } else { 0.0 };
    // 🔥 the condition on L and on E keeps out the short peaks (an app opening). The third rule
    // also asks E ≥ 120 s, as the first one: without it, on a quiet machine (MAD at its floor)
    // any app that has just opened and works hard would be an outlier.
    let cpu = (x.w >= 60.0 && l >= 20.0 && x.e >= 120.0)
        || (l >= 50.0 && x.e >= 600.0)
        || (z.w >= Z_LIMIT && z.l >= Z_LIMIT && x.w >= 30.0 && x.e >= 120.0);
    if cpu {
        out.push("cpu");
    }
    if lim.ram > 0.0 && (x.m >= 0.10 * lim.ram || (z.m >= Z_LIMIT && x.m >= 0.05 * lim.ram)) {
        out.push("mem");
    }
    if x.g >= 50.0 * MB && x.g >= 0.05 * x.m {
        out.push("grow");
    }
    if !f.system && f.dev_runtime && x.e >= lim.ghost_age && !f.has_window && (f.parent_dead || f.listening) {
        out.push("ghost");
    }
    if f.startup {
        out.push("startup");
    }
    if f.system {
        out.push("system");
    }
    out
}

/// What the user may do on an app's processes: nothing on the system's.
pub fn proc_actions(f: &Facts) -> Vec<&'static str> {
    if f.system { vec![] } else { vec!["close", "force"] }
}

/// Order of the list: the worst first.
pub fn severity(fl: &[&str], x: &Metrics, ram: f64) -> f64 {
    let mut s = 0.0;
    for f in fl {
        s += match *f {
            "cpu" => 8.0,
            "mem" => 6.0,
            "ghost" => 5.0,
            "grow" => 3.0,
            "startup" => 1.0,
            _ => 0.0,
        };
    }
    s + x.w / 100.0 + if ram > 0.0 { x.m / ram * 4.0 } else { 0.0 }
}

/// Development runtimes for 👻 (docs/RISORSE.md §4).
pub fn is_dev_runtime(exe_name: &str) -> bool {
    let n = exe_name.to_ascii_lowercase();
    let n = n.strip_suffix(".exe").unwrap_or(&n);
    const EXACT: [&str; 22] = [
        "node", "nodejs", "deno", "bun", "ruby", "java", "javaw", "php", "php-fpm", "go", "dotnet", "docker",
        "perl", "uv", "uvx", "esbuild", "beam.smp", "erl", "gradle", "tsx", "ts-node", "npm",
    ];
    if EXACT.contains(&n) {
        return true;
    }
    // python, python3, python3.12, pythonw…
    n.starts_with("python") || n.starts_with("ruby") || n.starts_with("php") || n.starts_with("node")
}

/// The name of the unit systemd-oomd or the kernel log speaks of, as the user knows it:
/// "/user.slice/…/app-gnome-code\x2dinsiders-12345.scope" → "code-insiders".
#[cfg_attr(windows, allow(dead_code))]
pub fn unit_label(s: &str) -> String {
    let last = s.trim().trim_end_matches('/').rsplit('/').next().unwrap_or(s).trim();
    let mut n = last.trim_end_matches(".scope").trim_end_matches(".service").to_string();
    for p in ["app-gnome-", "app-flatpak-", "app-kde-", "app-"] {
        if let Some(r) = n.strip_prefix(p) {
            n = r.to_string();
            break;
        }
    }
    if let Some(i) = n.rfind('-') {
        if i > 0 && n[i + 1..].chars().all(|c| c.is_ascii_digit()) && i + 1 < n.len() {
            n.truncate(i);
        }
    }
    let n = n.replace("\\x2d", "-").replace("\\x20", " ");
    n.strip_prefix("snap.").map(|r| r.split('.').next().unwrap_or(r).to_string()).unwrap_or(n)
}

/// How processes become one app: development runtimes by their script, programs in a
/// `bin` folder by their file, everything else by the folder it is installed in (all the
/// «code-insiders» helpers together). Windows: by the program's path.
pub fn group_key(exe: Option<&str>, name: &str, args: &[String], windows: bool) -> (String, String) {
    let Some(exe) = exe.filter(|e| !e.is_empty()) else {
        let base = name.split(['/', ':']).next().unwrap_or(name).to_string();
        return (format!("name:{}", base), base);
    };
    let exe = exe.trim_end_matches(" (deleted)");
    let file = exe.rsplit(['/', '\\']).next().unwrap_or(exe).to_string();
    let stem = if windows { file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(&file).to_string() } else { file.clone() };
    let norm = |s: &str| if windows { s.to_lowercase() } else { s.to_string() };
    if is_dev_runtime(&file) {
        if let Some(script) = main_script(args) {
            let short = script.rsplit(['/', '\\']).next().unwrap_or(&script).to_string();
            return (format!("{}|{}", norm(exe), script), format!("{} {}", stem, short));
        }
        return (norm(exe), stem);
    }
    if windows {
        return (norm(exe), stem);
    }
    let parent = exe.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let dir_name = parent.rsplit('/').next().unwrap_or("");
    if parent.is_empty() || dir_name == "bin" || dir_name == "sbin" {
        (exe.to_string(), stem)
    } else {
        (parent.to_string(), stem)
    }
}

/// The script a runtime runs: `node server.js` → server.js, `python -m http.server` → -m http.server.
pub fn main_script(args: &[String]) -> Option<String> {
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        if a == "-m" || a == "-jar" {
            return it.next().map(|n| format!("{} {}", a, n));
        }
        if a == "-e" || a == "--eval" || a == "-c" || a == "-p" {
            return Some(a.clone());
        }
        if a == "-cp" || a == "-classpath" || a == "--require" || a == "-r" {
            it.next();
            continue;
        }
        if a.starts_with('-') {
            continue;
        }
        return Some(a.clone());
    }
    None
}

/// Puts `Hidden=true` (and SuriClean's mark) in the [Desktop Entry] group of a .desktop file.
#[cfg_attr(windows, allow(dead_code))]
pub fn hide_desktop(text: &str, mark: &str) -> String {
    let mut out = vec![];
    let mut in_entry = false;
    let mut done = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if in_entry && !done {
                out.push("Hidden=true".to_string());
                out.push(format!("{}=true", mark));
                done = true;
            }
            in_entry = t == "[Desktop Entry]";
            out.push(line.to_string());
            continue;
        }
        if in_entry && (t.starts_with("Hidden=") || t.starts_with("X-SuriClean-")) {
            continue;
        }
        out.push(line.to_string());
    }
    if !done {
        if !text.contains("[Desktop Entry]") {
            out.insert(0, "[Desktop Entry]".to_string());
        }
        out.push("Hidden=true".to_string());
        out.push(format!("{}=true", mark));
    }
    out.join("\n") + "\n"
}

/// The opposite of `hide_desktop`.
#[cfg_attr(windows, allow(dead_code))]
pub fn unhide_desktop(text: &str) -> String {
    text.lines()
        .filter(|l| {
            let t = l.trim();
            !t.starts_with("Hidden=") && !t.starts_with("X-SuriClean-")
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

// ───────────────────────── output ─────────────────────────

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Pressure {
    /// "ok" | "warn" | "high"
    pub level: &'static str,
    pub value: f64,
    /// "psi" (Linux, % of time waiting for memory) | "avail" (% of the RAM available)
    pub kind: &'static str,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Oom {
    pub when: String,
    pub what: String,
    /// "oomd" | "kernel" | "windows"
    pub source: &'static str,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProcOut {
    pub id: Option<u64>,
    pub pid: u32,
    pub name: String,
    pub cmd: String,
    #[serde(flatten)]
    pub x: Metrics,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ServiceOut {
    pub id: Option<u64>,
    pub name: String,
    pub admin: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GroupOut {
    /// None: nothing can be done on it (system, other user)
    pub id: Option<u64>,
    pub name: String,
    pub path: String,
    pub system: bool,
    /// "root" | "other" | "session" | "service" for the 🛡️ apps
    pub why_system: Option<&'static str>,
    pub flags: Vec<&'static str>,
    #[serde(flatten)]
    pub x: Metrics,
    pub z: Z,
    pub ports: Vec<u16>,
    pub service: Option<ServiceOut>,
    pub startup_id: Option<u64>,
    pub actions: Vec<&'static str>,
    pub procs: Vec<ProcOut>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StartupOut {
    pub id: u64,
    pub name: String,
    pub detail: String,
    /// "autostart" | "userUnit" | "sysUnit" | "run" | "runAll" | "folder" | "service"
    pub kind: &'static str,
    pub enabled: bool,
    pub by_suri: bool,
    pub admin: bool,
    pub running: bool,
    /// "safe" | "review"
    pub risk: &'static str,
    pub actions: Vec<&'static str>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Swap {
    pub total: u64,
    pub used: u64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Breath {
    pub seconds: f64,
    pub cores: usize,
    pub ram: u64,
    pub available: u64,
    pub pressure: Pressure,
    pub swap: Swap,
    pub last_oom: Option<Oom>,
    pub groups: Vec<GroupOut>,
    pub startup: Vec<StartupOut>,
    pub services: Vec<StartupOut>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ActOut {
    pub ok: bool,
    /// a message for the page (m())
    pub message: String,
    /// new state of a startup item
    pub enabled: Option<bool>,
}

// ───────────────────────── registry ─────────────────────────

#[derive(Clone, Debug)]
struct ProcRef {
    pid: u32,
    start: u64,
    exe: Option<PathBuf>,
    name: String,
}

#[derive(Clone, Debug)]
#[allow(dead_code)] // the Win* ones exist on Windows only
enum Item {
    /// Linux .desktop file name in the autostart folders
    Autostart(String),
    UserUnit(String),
    SysUnit(String),
    WinRun { hklm: bool, name: String },
    WinFolder(String),
    WinService(String),
}

#[derive(Clone, Debug)]
enum Target {
    Procs { all: Vec<ProcRef>, roots: Vec<ProcRef> },
    Item(Item),
}

struct Entry {
    target: Target,
    actions: Vec<&'static str>,
}

fn registry() -> &'static Mutex<HashMap<u64, Entry>> {
    static R: OnceLock<Mutex<HashMap<u64, Entry>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register(reg: &mut HashMap<u64, Entry>, target: Target, actions: Vec<&'static str>) -> u64 {
    let id = scan::fresh_id();
    reg.insert(id, Entry { target, actions });
    id
}

// ───────────────────────── helpers ─────────────────────────

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Runs a program (no window on Windows) and gives its output, or None after `secs` seconds.
fn run_out(program: &str, args: &[&str], secs: u64) -> Option<String> {
    use std::process::Stdio;
    let mut child = scan::hidden_cmd(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = std::io::Read::read_to_end(&mut out, &mut s);
        s
    });
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let bytes = reader.join().ok()?;
    Some(String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_string())
}

fn ok_status(program: &str, args: &[&str]) -> bool {
    scan::hidden_cmd(program).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

fn base_lower(s: &str) -> String {
    let b = s.rsplit(['/', '\\']).next().unwrap_or(s).to_lowercase();
    b.strip_suffix(".exe").map(str::to_string).unwrap_or(b)
}

/// Programs that keep the desktop session alive: closing them logs out or breaks the desktop.
fn session_essential(name: &str, exe: Option<&Path>) -> bool {
    let n = base_lower(name);
    const NAMES: [&str; 62] = [
        "systemd", "(sd-pam)", "sd-pam", "dbus-daemon", "dbus-broker", "dbus-broker-launch", "gnome-shell", "gnome-session-binary",
        "gnome-session-ctl", "gnome-session", "xwayland", "xorg", "gdm-wayland-session", "gdm-x-session", "pipewire",
        "pipewire-pulse", "wireplumber", "pulseaudio", "plasmashell", "kwin_wayland", "kwin_x11", "ksmserver", "kded5", "kded6",
        "xdg-desktop-portal", "xdg-document-portal", "xdg-permission-store", "gnome-keyring-daemon", "ibus-daemon",
        "at-spi-bus-launcher", "at-spi2-registryd", "polkit-gnome-authentication-agent-1", "sshd", "login", "sudo", "su",
        "pkexec", "explorer", "dwm", "csrss", "winlogon", "sihost", "ctfmon", "runtimebroker", "shellexperiencehost",
        "startmenuexperiencehost", "searchhost", "searchapp", "textinputhost", "fontdrvhost", "conhost", "svchost",
        "taskhostw", "dllhost", "lsass", "smss", "services", "wininit", "system", "registry", "memory compression", "audiodg",
    ];
    if NAMES.contains(&n.as_str()) || n.starts_with("gsd-") || n.starts_with("xdg-desktop-portal") || n.starts_with("gvfs") {
        return true;
    }
    if let Some(e) = exe {
        let s = e.to_string_lossy().to_lowercase();
        if cfg!(windows) {
            let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()).to_lowercase();
            return s.starts_with(&(root + "\\"));
        }
        return s.starts_with("/usr/libexec/") || s.starts_with("/usr/lib/systemd/") || s.starts_with("/lib/systemd/") || s.starts_with("/usr/lib/xorg/");
    }
    false
}

fn safe_unit_name(n: &str) -> bool {
    !n.is_empty() && n.len() < 256 && n.chars().all(|c| c.is_ascii_alphanumeric() || "@._:-\\".contains(c)) && !n.starts_with('-')
}

#[allow(dead_code)]
fn safe_service_name(n: &str) -> bool {
    !n.is_empty() && n.len() < 256 && n.chars().all(|c| c.is_ascii_alphanumeric() || " _.-@$#{}~".contains(c)) && !n.starts_with('-')
}

fn record_file() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("SuriClean").join("breath-disabled.json"))
}

/// What SuriClean switched off, to switch it back on: {"userUnits": [...], "winServices": {name: mode}}.
fn record_read() -> serde_json::Value {
    record_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!({ "userUnits": [], "winServices": {} }))
}

fn record_write(v: &serde_json::Value) {
    if let Some(f) = record_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, serde_json::to_string_pretty(v).unwrap_or_default());
    }
}

#[allow(dead_code)]
fn record_has_unit(name: &str) -> bool {
    record_read()["userUnits"].as_array().map(|a| a.iter().any(|x| x.as_str() == Some(name))).unwrap_or(false)
}

#[allow(dead_code)]
fn record_set_unit(name: &str, on: bool) {
    let mut v = record_read();
    let mut list: Vec<String> = v["userUnits"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    list.retain(|x| x != name);
    if on {
        list.push(name.to_string());
    }
    v["userUnits"] = serde_json::json!(list);
    record_write(&v);
}

#[allow(dead_code)]
fn record_service_mode(name: &str) -> Option<String> {
    record_read()["winServices"][name].as_str().map(str::to_string)
}

#[allow(dead_code)]
fn record_set_service(name: &str, mode: Option<&str>) {
    let mut v = record_read();
    if !v["winServices"].is_object() {
        v["winServices"] = serde_json::json!({});
    }
    if let Some(obj) = v["winServices"].as_object_mut() {
        match mode {
            Some(md) => { obj.insert(name.to_string(), serde_json::json!(md)); }
            None => { obj.remove(name); }
        }
    }
    record_write(&v);
}

// ───────────────────────── platform: measuring ─────────────────────────

/// CPU time used so far, seconds, by pid; and (Windows) the processes with a window.
#[derive(Default)]
struct CpuSnap {
    t: HashMap<u32, f64>,
    windows: HashSet<u32>,
}

#[cfg(not(windows))]
fn cpu_snap() -> CpuSnap {
    #[cfg(unix)]
    let hz = {
        let v = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        if v > 0 { v as f64 } else { 100.0 }
    };
    #[cfg(not(unix))]
    let hz = 100.0;
    let mut s = CpuSnap::default();
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
            let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else { continue };
            // fields after the name in parentheses: state is the 3rd field, utime the 14th, stime the 15th
            let Some(rest) = stat.rfind(')').map(|i| &stat[i + 1..]) else { continue };
            let f: Vec<&str> = rest.split_whitespace().collect();
            if f.len() > 12 {
                let ut: f64 = f[11].parse().unwrap_or(0.0);
                let st: f64 = f[12].parse().unwrap_or(0.0);
                s.t.insert(pid, (ut + st) / hz);
            }
        }
    }
    s
}

#[cfg(windows)]
fn cpu_snap() -> CpuSnap {
    let mut s = CpuSnap::default();
    let script = "$o=@(Get-Process | ForEach-Object { [pscustomobject]@{p=$_.Id; t=$(if($_.TotalProcessorTime){$_.TotalProcessorTime.Ticks}else{-1}); w=[int64]$_.MainWindowHandle} })\nConvertTo-Json -Compress -InputObject $o";
    if let Some(v) = powershell_json(script) {
        for o in v.as_array().cloned().unwrap_or_default() {
            let pid = o["p"].as_u64().unwrap_or(0) as u32;
            let t = o["t"].as_i64().unwrap_or(-1);
            if t >= 0 {
                s.t.insert(pid, t as f64 / 1e7);
            }
            if o["w"].as_i64().unwrap_or(0) != 0 {
                s.windows.insert(pid);
            }
        }
    }
    s
}

/// Real memory: Linux PSS from smaps_rollup when readable (RSS otherwise), Windows the working set.
fn real_memory(p: &Process) -> u64 {
    #[cfg(not(windows))]
    {
        if let Ok(t) = std::fs::read_to_string(format!("/proc/{}/smaps_rollup", p.pid().as_u32())) {
            for l in t.lines() {
                if let Some(r) = l.strip_prefix("Pss:") {
                    if let Ok(kb) = r.trim().trim_end_matches("kB").trim().parse::<u64>() {
                        return kb * 1024;
                    }
                }
            }
        }
    }
    p.memory()
}

/// Listening TCP ports by pid.
#[cfg(not(windows))]
fn listening_ports() -> HashMap<u32, Vec<u16>> {
    let mut inodes: HashMap<u64, u16> = HashMap::new();
    for f in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(t) = std::fs::read_to_string(f) else { continue };
        for line in t.lines().skip(1) {
            let c: Vec<&str> = line.split_whitespace().collect();
            if c.len() > 9 && c[3] == "0A" {
                let port = c[1].rsplit(':').next().and_then(|h| u16::from_str_radix(h, 16).ok());
                let inode = c[9].parse::<u64>().ok();
                if let (Some(p), Some(i)) = (port, inode) {
                    if i != 0 {
                        inodes.insert(i, p);
                    }
                }
            }
        }
    }
    let mut out: HashMap<u32, Vec<u16>> = HashMap::new();
    if inodes.is_empty() {
        return out;
    }
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
            let Ok(fds) = std::fs::read_dir(e.path().join("fd")) else { continue };
            for fd in fds.flatten() {
                let Ok(l) = std::fs::read_link(fd.path()) else { continue };
                let l = l.to_string_lossy();
                if let Some(n) = l.strip_prefix("socket:[").and_then(|r| r.strip_suffix(']')).and_then(|n| n.parse::<u64>().ok()) {
                    if let Some(p) = inodes.get(&n) {
                        let v = out.entry(pid).or_default();
                        if !v.contains(p) {
                            v.push(*p);
                        }
                    }
                }
            }
        }
    }
    out
}

#[cfg(windows)]
fn listening_ports() -> HashMap<u32, Vec<u16>> {
    // «LISTENING» is translated: a listening line is the one whose remote address has port 0
    let mut out: HashMap<u32, Vec<u16>> = HashMap::new();
    if let Some(t) = run_out("netstat", &["-ano", "-p", "TCP"], 10).into_iter().chain(run_out("netstat", &["-ano", "-p", "TCPv6"], 10)).reduce(|a, b| a + "\n" + &b) {
        for line in t.lines() {
            let c: Vec<&str> = line.split_whitespace().collect();
            if c.len() == 5 && c[0].eq_ignore_ascii_case("TCP") && c[2].ends_with(":0") {
                let port = c[1].rsplit(':').next().and_then(|p| p.parse::<u16>().ok());
                if let (Some(p), Ok(pid)) = (port, c[4].parse::<u32>()) {
                    let v = out.entry(pid).or_default();
                    if !v.contains(&p) {
                        v.push(p);
                    }
                }
            }
        }
    }
    out
}

/// The systemd unit a process runs in (Linux): (name, user unit, part of the session).
#[derive(Clone, Debug)]
struct Unit {
    name: String,
    user: bool,
    session: bool,
}

#[cfg(not(windows))]
fn cgroup_unit(pid: u32) -> Option<Unit> {
    let t = std::fs::read_to_string(format!("/proc/{}/cgroup", pid)).ok()?;
    let path = t.lines().find_map(|l| l.strip_prefix("0::"))?.trim().to_string();
    let last = path.rsplit('/').next()?;
    if !last.ends_with(".service") {
        return None;
    }
    let user = path.contains("/user@");
    if !user && !path.starts_with("/system.slice/") {
        return None;
    }
    Some(Unit { name: last.to_string(), user, session: path.contains("/session.slice/") || last.starts_with("user@") })
}

#[cfg(windows)]
fn cgroup_unit(_pid: u32) -> Option<Unit> {
    None
}

fn pressure(sys: &System) -> Pressure {
    #[cfg(not(windows))]
    if let Ok(t) = std::fs::read_to_string("/proc/pressure/memory") {
        if let Some(v) = t.lines().find(|l| l.starts_with("some")).and_then(|l| l.split_whitespace().find_map(|w| w.strip_prefix("avg10="))).and_then(|v| v.parse::<f64>().ok()) {
            let level = if v >= 50.0 { "high" } else if v >= 20.0 { "warn" } else { "ok" };
            return Pressure { level, value: v, kind: "psi" };
        }
    }
    let total = sys.total_memory().max(1) as f64;
    let avail = sys.available_memory() as f64 / total * 100.0;
    let level = if avail < 10.0 { "high" } else if avail < 20.0 { "warn" } else { "ok" };
    Pressure { level, value: avail, kind: "avail" }
}

/// The last process the system closed for lack of memory (best effort).
#[cfg(not(windows))]
fn last_oom() -> Option<Oom> {
    let mut best: Option<Oom> = None;
    if let Some(out) = run_out("journalctl", &["-u", "systemd-oomd", "-n", "50", "-o", "short-iso", "--no-pager"], 8) {
        for line in out.lines().rev() {
            if let Some(i) = line.find("Killed ") {
                let rest = &line[i + 7..];
                let target = rest.split(" due to").next().unwrap_or(rest);
                best = Some(Oom { when: line.split_whitespace().next().unwrap_or("").to_string(), what: unit_label(target), source: "oomd" });
                break;
            }
        }
    }
    if let Some(out) = run_out("journalctl", &["-k", "-g", "Out of memory", "-n", "5", "-o", "short-iso", "--no-pager"], 8) {
        for line in out.lines().rev() {
            if let Some(i) = line.find("Killed process") {
                let rest = &line[i..];
                let name = rest.split_once('(').and_then(|(_, r)| r.split_once(')')).map(|(n, _)| n.to_string()).unwrap_or_default();
                let when = line.split_whitespace().next().unwrap_or("").to_string();
                if best.as_ref().map_or(true, |b| when > b.when) {
                    best = Some(Oom { when, what: name, source: "kernel" });
                }
                break;
            }
        }
    }
    best
}

/// Windows does not close apps by itself: the last «low memory» diagnosis names the biggest one.
#[cfg(windows)]
fn last_oom() -> Option<Oom> {
    let script = "$e=Get-WinEvent -FilterHashtable @{LogName='System';ProviderName='Microsoft-Windows-Resource-Exhaustion-Detector';Id=2004} -MaxEvents 1 -ErrorAction SilentlyContinue\nif($e){ ConvertTo-Json -Compress -InputObject @([pscustomobject]@{w=$e.TimeCreated.ToString('s'); m=[string]$e.Message}) } else { '[]' }";
    let v = powershell_json(script)?;
    let o = v.as_array()?.first()?.clone();
    let msg = o["m"].as_str().unwrap_or("");
    let i = msg.to_ascii_lowercase().find(".exe (")?;
    let start = msg[..i].char_indices().rev().find(|(_, c)| c.is_whitespace() || *c == ':').map(|(j, c)| j + c.len_utf8()).unwrap_or(0);
    Some(Oom { when: o["w"].as_str().unwrap_or("").to_string(), what: msg[start..i + 4].to_string(), source: "windows" })
}

// ───────────────────────── platform: Windows helpers ─────────────────────────

#[allow(dead_code)]
fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// PowerShell's -EncodedCommand: base64 of the UTF-16LE script (no quoting problems).
#[allow(dead_code)]
fn ps_encoded(script: &str) -> String {
    let full = format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8\n$ErrorActionPreference='SilentlyContinue'\n$ProgressPreference='SilentlyContinue'\n{}", script);
    let bytes: Vec<u8> = full.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    base64(&bytes)
}

#[allow(dead_code)]
fn powershell_json(script: &str) -> Option<serde_json::Value> {
    let enc = ps_encoded(script);
    let out = run_out("powershell", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &enc], 25)?;
    serde_json::from_str(out.trim()).ok()
}

/// A text for a single-quoted PowerShell string.
#[allow(dead_code)]
fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

#[allow(dead_code)]
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
#[allow(dead_code)]
const DISABLED_RUN_KEY: &str = "Software\\SuriClean\\DisabledRun";

/// Moves a Run value between the Run key and SuriClean's spare key, keeping its type.
#[allow(dead_code)]
fn ps_move_run(hive: &str, name: &str, disable: bool) -> String {
    let (from, to) = if disable { (RUN_KEY, DISABLED_RUN_KEY) } else { (DISABLED_RUN_KEY, RUN_KEY) };
    format!(
        "$ErrorActionPreference='Stop'\n$s={}; $d={}; $n={}\n$k=Get-Item -LiteralPath $s\n$v=$k.GetValue($n,$null,'DoNotExpandEnvironmentNames')\nif($v -eq $null){{exit 3}}\n$t=$k.GetValueKind($n)\nif(-not (Test-Path -LiteralPath $d)){{New-Item -Path $d -Force | Out-Null}}\nNew-ItemProperty -LiteralPath $d -Name $n -Value $v -PropertyType $t -Force | Out-Null\nRemove-ItemProperty -LiteralPath $s -Name $n",
        ps_quote(&format!("{}:\\{}", hive, from)), ps_quote(&format!("{}:\\{}", hive, to)), ps_quote(name)
    )
}

#[allow(dead_code)]
fn startup_folder() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("Microsoft\\Windows\\Start Menu\\Programs\\Startup"))
}

#[allow(dead_code)]
fn startup_spare() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("SuriClean").join("DisabledStartup"))
}

#[allow(dead_code)]
fn win_service_state(name: &str) -> Option<(String, String)> {
    let v = powershell_json(&format!("$s=Get-Service -Name {}\nConvertTo-Json -Compress -InputObject @([pscustomobject]@{{st=[string]$s.Status; m=[string]$s.StartType}})", ps_quote(name)))?;
    let o = v.as_array()?.first()?.clone();
    Some((o["st"].as_str()?.to_string(), o["m"].as_str()?.to_string()))
}

// ───────────────────────── platform: startup items ─────────────────────────

/// Collected while the samples are taken.
#[derive(Default)]
struct Context {
    startup: Vec<(StartupOut, Item, Vec<&'static str>)>,
    services: Vec<(StartupOut, Item, Vec<&'static str>)>,
    /// program file name (lower case) → index in `startup`
    bins: HashMap<String, usize>,
    /// user units that start by themselves → index in `startup`
    units: HashMap<String, usize>,
    /// Windows: service process id → (service name, index in `startup`)
    service_pids: HashMap<u32, (String, usize)>,
    oom: Option<Oom>,
}

fn out(name: String, detail: String, kind: &'static str, enabled: bool, by_suri: bool, admin: bool, running: bool, risk: &'static str) -> StartupOut {
    StartupOut { id: 0, name, detail, kind, enabled, by_suri, admin, running, risk, actions: vec![] }
}

/// First program of an Exec= / Run value line, as a lower-case file name without .exe.
pub fn command_bin(cmd: &str) -> String {
    let mut toks: Vec<String> = vec![];
    let mut cur = String::new();
    let mut q = false;
    for c in cmd.chars() {
        match c {
            '"' => q = !q,
            c if c.is_whitespace() && !q => {
                if !cur.is_empty() {
                    toks.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        toks.push(cur);
    }
    let first = toks.into_iter().find(|t| {
        let b = base_lower(t);
        !(b == "env" || (t.contains('=') && !t.contains('/') && !t.contains('\\')) || t.starts_with('-'))
    });
    first.map(|f| base_lower(&f)).unwrap_or_default()
}

#[cfg(not(windows))]
fn desktop_value(text: &str, key: &str) -> Option<String> {
    let mut in_entry = false;
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            in_entry = t == "[Desktop Entry]";
            continue;
        }
        if in_entry {
            if let Some(v) = t.strip_prefix(key).and_then(|r| r.trim_start().strip_prefix('=')) {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn autostart_dirs() -> (PathBuf, PathBuf) {
    (dirs::config_dir().unwrap_or_else(|| scan::home().join(".config")).join("autostart"), PathBuf::from("/etc/xdg/autostart"))
}

#[cfg(not(windows))]
fn collect_context() -> Context {
    let mut c = Context::default();
    // login items (.desktop files): the user's folder wins over the system one
    let (user_dir, sys_dir) = autostart_dirs();
    let desktops: Vec<String> = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().split(':').map(|s| s.to_lowercase()).filter(|s| !s.is_empty()).collect();
    let mut names: Vec<String> = vec![];
    for d in [&user_dir, &sys_dir] {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.ends_with(".desktop") && !names.contains(&n) {
                    names.push(n);
                }
            }
        }
    }
    names.sort();
    for n in names {
        let up = user_dir.join(&n);
        let sp = sys_dir.join(&n);
        let user_text = std::fs::read_to_string(&up).ok();
        let sys_text = std::fs::read_to_string(&sp).ok();
        let Some(text) = user_text.clone().or(sys_text.clone()) else { continue };
        // what the system file says (the user's copy may only carry Hidden=true)
        let full = sys_text.clone().unwrap_or_else(|| text.clone());
        let get = |k: &str| desktop_value(&text, k).or_else(|| desktop_value(&full, k));
        if let Some(only) = get("OnlyShowIn") {
            if !desktops.is_empty() && !only.split(';').any(|d| desktops.contains(&d.to_lowercase())) {
                continue;
            }
        }
        if let Some(not) = get("NotShowIn") {
            if not.split(';').any(|d| desktops.contains(&d.to_lowercase())) {
                continue;
            }
        }
        let exec = get("Exec").unwrap_or_default();
        // parts of the desktop session: not offered
        let phase = get("X-GNOME-Autostart-Phase").unwrap_or_default();
        let bin = command_bin(&exec);
        if (!phase.is_empty() && phase != "Applications") || session_essential(&bin, None)
            || ["org.gnome.SettingsDaemon", "gnome-keyring", "at-spi", "ibus", "pipewire", "pulseaudio", "xdg-", "polkit", "gnome-initial-setup", "org.gnome.Shell", "geoclue"].iter().any(|p| n.starts_with(p))
            || exec.starts_with("/usr/libexec/") || exec.starts_with("/usr/lib/") {
            continue;
        }
        let hidden = desktop_value(&text, "Hidden").map(|v| v == "true").unwrap_or(false);
        let gnome_off = desktop_value(&text, "X-GNOME-Autostart-enabled").map(|v| v == "false").unwrap_or(false);
        let by_suri = desktop_value(&text, "X-SuriClean-Hidden").is_some() || desktop_value(&text, "X-SuriClean-Copy").is_some();
        let enabled = !hidden && !gnome_off;
        let name = get("Name").unwrap_or_else(|| n.trim_end_matches(".desktop").to_string());
        let risk = if sys_text.is_some() { "review" } else { "safe" };
        let mut o = out(name, exec.clone(), "autostart", enabled, by_suri, false, false, risk);
        let actions = if enabled { vec!["disable_startup"] } else if by_suri { vec!["enable_startup"] } else { vec![] };
        o.actions = actions.clone();
        if enabled && !bin.is_empty() && !is_dev_runtime(&bin) {
            c.bins.insert(bin, c.startup.len());
        }
        c.startup.push((o, Item::Autostart(n), actions));
    }
    // user services: no password to stop or switch off
    let essential_unit = |u: &str| {
        ["dbus", "pipewire", "wireplumber", "pulseaudio", "gnome-", "org.gnome.", "org.freedesktop.", "xdg-", "gvfs-", "at-spi", "gpg-agent", "ssh-agent",
         "evolution-", "tracker-", "filter-chain", "snap.", "systemd-", "obex", "plasma-", "kde-", "dconf", "ibus"].iter().any(|p| u.starts_with(p))
    };
    let running_user: HashSet<String> = run_out("systemctl", &["--user", "list-units", "--type=service", "--state=running", "--no-legend", "--plain", "--no-pager"], 8)
        .unwrap_or_default().lines().filter_map(|l| l.split_whitespace().next().map(str::to_string)).collect();
    let mut seen: HashSet<String> = HashSet::new();
    if let Some(t) = run_out("systemctl", &["--user", "list-unit-files", "--type=service", "--state=enabled", "--no-legend", "--plain", "--no-pager"], 8) {
        for l in t.lines() {
            let Some(u) = l.split_whitespace().next() else { continue };
            if !u.ends_with(".service") || u.contains('@') || essential_unit(u) || !safe_unit_name(u) {
                continue;
            }
            seen.insert(u.to_string());
            let running = running_user.contains(u);
            let mut actions = vec!["disable_startup"];
            if running {
                actions.push("stop_service");
            }
            let mut o = out(u.trim_end_matches(".service").to_string(), u.to_string(), "userUnit", true, false, false, running, "review");
            o.actions = actions.clone();
            c.units.insert(u.to_string(), c.startup.len());
            c.startup.push((o, Item::UserUnit(u.to_string()), actions));
        }
    }
    for u in record_read()["userUnits"].as_array().cloned().unwrap_or_default() {
        let Some(u) = u.as_str() else { continue };
        if seen.contains(u) || !safe_unit_name(u) {
            continue;
        }
        let mut o = out(u.trim_end_matches(".service").to_string(), u.to_string(), "userUnit", false, true, false, running_user.contains(u), "review");
        o.actions = vec!["enable_startup"];
        c.startup.push((o, Item::UserUnit(u.to_string()), vec!["enable_startup"]));
    }
    // system services: stopped with the administrator password, to review
    let core = |u: &str| {
        ["systemd-", "dbus", "user@", "polkit", "gdm", "getty@", "NetworkManager", "wpa_supplicant", "accounts-daemon", "udisks2", "upower",
         "rtkit-daemon", "switcheroo-control", "power-profiles-daemon", "ssh", "sshd", "rsyslog", "snapd", "packagekit", "apparmor", "auditd",
         "lightdm", "sddm", "display-manager", "systemd", "init", "console-", "keyboard-", "irqbalance", "thermald", "bluetooth", "colord",
         "fwupd", "avahi-daemon", "cron", "unattended-upgrades", "networkd-dispatcher", "ModemManager", "chrony", "ntp"].iter().any(|p| u.starts_with(p))
    };
    if let Some(t) = run_out("systemctl", &["list-units", "--type=service", "--state=running", "--no-legend", "--plain", "--no-pager"], 8) {
        for l in t.lines() {
            let parts: Vec<&str> = l.split_whitespace().collect();
            let Some(u) = parts.first().copied() else { continue };
            if !u.ends_with(".service") || core(u) || !safe_unit_name(u) {
                continue;
            }
            let desc = parts.get(4..).map(|d| d.join(" ")).unwrap_or_default();
            let mut o = out(u.trim_end_matches(".service").to_string(), desc, "sysUnit", true, false, true, true, "review");
            o.actions = vec!["stop_service"];
            c.services.push((o, Item::SysUnit(u.to_string()), vec!["stop_service"]));
        }
    }
    c.oom = last_oom();
    c
}

#[cfg(windows)]
fn collect_context() -> Context {
    let mut c = Context::default();
    // Run keys (and SuriClean's spare key with what it switched off)
    let script = "$out=@()\nforeach($h in 'HKCU','HKLM'){\n foreach($k in @(@{p=\"${h}:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\";d=0},@{p=\"${h}:\\Software\\SuriClean\\DisabledRun\";d=1})){\n  $key=Get-Item -LiteralPath $k.p\n  if($key){ foreach($n in $key.GetValueNames()){ if($n -eq ''){continue}\n   $off=$false\n   if($k.d -eq 0){ $a=Get-Item -LiteralPath \"${h}:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run\"; if($a){ $b=$a.GetValue($n); if($b -is [byte[]] -and $b.Length -gt 0 -and ($b[0] % 2) -eq 1){$off=$true} } }\n   $out+=[pscustomobject]@{h=$h;n=$n;v=[string]$key.GetValue($n,$null,'DoNotExpandEnvironmentNames');s=$k.d;off=$off} } }\n }\n}\nConvertTo-Json -Compress -InputObject @($out)";
    for o in powershell_json(script).and_then(|v| v.as_array().cloned()).unwrap_or_default() {
        let hklm = o["h"].as_str() == Some("HKLM");
        let name = o["n"].as_str().unwrap_or("").to_string();
        let value = o["v"].as_str().unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        let spare = o["s"].as_i64() == Some(1);
        let off = o["off"].as_bool().unwrap_or(false);
        let enabled = !spare && !off;
        let actions = if spare { vec!["enable_startup"] } else if off { vec![] } else { vec!["disable_startup"] };
        let mut so = out(name.clone(), value.clone(), if hklm { "runAll" } else { "run" }, enabled, spare, hklm, false, if hklm { "review" } else { "safe" });
        so.actions = actions.clone();
        let bin = command_bin(&value);
        if enabled && !bin.is_empty() && !is_dev_runtime(&bin) {
            c.bins.insert(bin, c.startup.len());
        }
        c.startup.push((so, Item::WinRun { hklm, name }, actions));
    }
    // the user's Startup folder, and what SuriClean moved aside
    for (dir, on) in [(startup_folder(), true), (startup_spare(), false)] {
        let Some(dir) = dir else { continue };
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.eq_ignore_ascii_case("desktop.ini") || !e.path().is_file() {
                continue;
            }
            let actions = if on { vec!["disable_startup"] } else { vec!["enable_startup"] };
            let stem = Path::new(&n).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| n.clone());
            let mut so = out(stem.clone(), e.path().to_string_lossy().to_string(), "folder", on, !on, false, false, "safe");
            so.actions = actions.clone();
            if on {
                c.bins.insert(stem.to_lowercase(), c.startup.len());
            }
            c.startup.push((so, Item::WinFolder(n), actions));
        }
    }
    // services that are not part of Windows (their program is outside the Windows folder)
    let script = "$s=@(Get-CimInstance Win32_Service | Where-Object { $_.PathName -and $_.PathName -notmatch '(?i)\\\\windows\\\\' } | ForEach-Object { [pscustomobject]@{n=$_.Name;d=$_.DisplayName;st=$_.State;m=$_.StartMode;dl=[bool]$_.DelayedAutoStart;p=[int64]$_.ProcessId;x=$_.PathName} })\nConvertTo-Json -Compress -InputObject $s";
    let rec = record_read();
    for o in powershell_json(script).and_then(|v| v.as_array().cloned()).unwrap_or_default() {
        let name = o["n"].as_str().unwrap_or("").to_string();
        if !safe_service_name(&name) {
            continue;
        }
        let running = o["st"].as_str() == Some("Running");
        let auto = o["m"].as_str() == Some("Auto");
        let ours = rec["winServices"][&name].is_string();
        if !(running || auto || ours) {
            continue;
        }
        let mut actions = vec![];
        if running {
            actions.push("stop_service");
        }
        if auto {
            actions.push("disable_startup");
        } else if ours {
            actions.push("enable_startup");
        }
        let display = o["d"].as_str().unwrap_or(&name).to_string();
        let mut so = out(display, o["x"].as_str().unwrap_or("").to_string(), "service", auto, ours && !auto, true, running, "review");
        so.actions = actions.clone();
        let pid = o["p"].as_u64().unwrap_or(0) as u32;
        if pid > 4 {
            c.service_pids.insert(pid, (name.clone(), c.startup.len()));
        }
        c.startup.push((so, Item::WinService(name), actions));
    }
    c.oom = last_oom();
    c
}

// ───────────────────────── sampling ─────────────────────────

struct Proc {
    pid: u32,
    ppid: Option<u32>,
    name: String,
    exe: Option<PathBuf>,
    args: Vec<String>,
    start: u64,
    /// why it is not the user's: "root" | "other" | "session"
    system: Option<&'static str>,
    x: Metrics,
    window: bool,
    unit: Option<Unit>,
    ports: Vec<u16>,
}

fn refresh_kind() -> ProcessRefreshKind {
    ProcessRefreshKind::new().with_cpu().with_memory().with_exe(UpdateKind::OnlyIfNotSet).with_user(UpdateKind::OnlyIfNotSet).with_cmd(UpdateKind::OnlyIfNotSet)
}

fn is_thread(p: &Process) -> bool {
    p.thread_kind().is_some()
}

/// Two samples `seconds` apart, then the statistics and the rules. `ghost_age` is the 👻 age.
pub fn sample(seconds: f64, rep: &Reporter, ghost_age: f64) -> Result<Breath, String> {
    let seconds = if seconds.is_finite() { seconds.clamp(2.0, 120.0) } else { 20.0 };
    rep.report_force(&m("web.rs.breath.p.start", &[]), Some(0.0));
    let ctx_thread = std::thread::spawn(collect_context);
    let mut sys = System::new();
    sys.refresh_memory();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh_kind());
    let t0 = Instant::now();
    let snap0 = cpu_snap();
    let mem0: HashMap<u32, u64> = sys.processes().values().filter(|p| !is_thread(p)).map(|p| (p.pid().as_u32(), real_memory(p))).collect();
    let total = Duration::from_secs_f64(seconds);
    let mut last_left = u64::MAX;
    loop {
        if rep.cancelled() {
            return Err(m("web.rs.breath.cancelled", &[]));
        }
        let el = t0.elapsed();
        if el >= total {
            break;
        }
        let left = (total - el).as_secs() + 1;
        if left != last_left {
            last_left = left;
            rep.report_force(&m("web.rs.breath.p.watching", &[&left.to_string()]), Some(el.as_secs_f64() / total.as_secs_f64() * 0.9));
        }
        std::thread::sleep(Duration::from_millis(200).min(total - el));
    }
    rep.report_force(&m("web.rs.breath.p.reading", &[]), Some(0.92));
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh_kind());
    sys.refresh_memory();
    let dt = t0.elapsed().as_secs_f64().max(0.1);
    let snap1 = cpu_snap();
    let ports = listening_ports();
    let ctx = ctx_thread.join().unwrap_or_default();
    if rep.cancelled() {
        return Err(m("web.rs.breath.cancelled", &[]));
    }
    let ram = sys.total_memory();
    let now = now_secs();
    let me = std::process::id();
    let my_uid = sys.process(Pid::from_u32(me)).and_then(|p| p.user_id().cloned());

    // SuriClean and what it started (its webview) are left out
    let parent_of: HashMap<u32, u32> = sys.processes().values().filter_map(|p| p.parent().map(|pp| (p.pid().as_u32(), pp.as_u32()))).collect();
    let is_ours = |pid: u32| {
        let mut cur = pid;
        for _ in 0..64 {
            if cur == me {
                return true;
            }
            match parent_of.get(&cur) {
                Some(&p) if p != cur => cur = p,
                _ => return false,
            }
        }
        false
    };

    let mut procs: Vec<Proc> = vec![];
    for p in sys.processes().values() {
        let pid = p.pid().as_u32();
        if is_thread(p) || pid <= 4 || is_ours(pid) {
            continue;
        }
        let name = p.name().to_string_lossy().to_string();
        let exe = p.exe().map(Path::to_path_buf).filter(|e| !e.as_os_str().is_empty());
        let start = p.start_time();
        let e = now.saturating_sub(start) as f64;
        let (t0v, t1v) = (snap0.t.get(&pid).copied(), snap1.t.get(&pid).copied());
        let (w, l, l_known) = match t1v {
            Some(t1) => {
                // a process born during the window: its whole CPU time is in the window
                let w = match t0v { Some(t0) => (t1 - t0).max(0.0) / dt * 100.0, None => t1 / dt.min(e.max(1.0)) * 100.0 };
                (w, if e >= 1.0 { t1 / e * 100.0 } else { w }, true)
            }
            None => (p.cpu_usage() as f64, 0.0, false),
        };
        let m1 = real_memory(p);
        let g = m1 as f64 - mem0.get(&pid).copied().unwrap_or(0) as f64;
        let mine = matches!((p.user_id(), &my_uid), (Some(a), Some(b)) if a == b);
        #[cfg(unix)]
        let root = p.user_id().map(|u| **u == 0).unwrap_or(false);
        #[cfg(not(unix))]
        let root = false;
        let system = if root { Some("root") } else if !mine { Some("other") } else if session_essential(&name, exe.as_deref()) { Some("session") } else { None };
        procs.push(Proc {
            pid,
            ppid: p.parent().map(|x| x.as_u32()),
            name,
            exe,
            args: p.cmd().iter().map(|a| a.to_string_lossy().to_string()).collect(),
            start,
            system,
            x: Metrics { e, l, l_known, w, m: m1 as f64, g },
            window: snap1.windows.contains(&pid),
            unit: cgroup_unit(pid),
            ports: ports.get(&pid).cloned().unwrap_or_default(),
        });
    }

    // ── one row per app ──
    let by_pid: HashMap<u32, usize> = procs.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
    let mut groups: Vec<(String, Vec<usize>)> = vec![];
    let mut index: HashMap<String, usize> = HashMap::new();
    for (i, p) in procs.iter().enumerate() {
        let (key, _) = group_key(p.exe.as_ref().map(|e| e.to_string_lossy().to_string()).as_deref(), &p.name, &p.args, cfg!(windows));
        let key = format!("{}#{}", p.system.unwrap_or("user"), key);
        match index.get(&key) {
            Some(&g) => groups[g].1.push(i),
            None => {
                index.insert(key.clone(), groups.len());
                groups.push((key, vec![i]));
            }
        }
    }

    struct G {
        name: String,
        path: String,
        system: Option<&'static str>,
        x: Metrics,
        facts: Facts,
        members: Vec<usize>,
        ports: Vec<u16>,
        unit: Option<Unit>,
        win_service: Option<(String, usize)>,
        startup: Option<usize>,
    }
    let mut gs: Vec<G> = vec![];
    for (_, members) in &groups {
        let mut members = members.clone();
        members.sort_by(|a, b| procs[*a].start.cmp(&procs[*b].start).then(procs[*a].pid.cmp(&procs[*b].pid)));
        let oldest = &procs[members[0]];
        let (_, display) = group_key(oldest.exe.as_ref().map(|e| e.to_string_lossy().to_string()).as_deref(), &oldest.name, &oldest.args, cfg!(windows));
        let e = oldest.x.e;
        let t_sum: f64 = members.iter().map(|&i| procs[i].x.l / 100.0 * procs[i].x.e).sum();
        let l_known = members.iter().all(|&i| procs[i].x.l_known);
        let x = Metrics {
            e,
            l: if e >= 1.0 { t_sum / e * 100.0 } else { 0.0 },
            l_known,
            w: members.iter().map(|&i| procs[i].x.w).sum(),
            m: members.iter().map(|&i| procs[i].x.m).sum(),
            g: members.iter().map(|&i| procs[i].x.g).sum(),
        };
        let mut ports: Vec<u16> = members.iter().flat_map(|&i| procs[i].ports.clone()).collect();
        ports.sort();
        ports.dedup();
        let parent_dead = members.iter().any(|&i| {
            let p = &procs[i];
            match p.ppid {
                None | Some(0) | Some(1) => true,
                Some(pp) => match by_pid.get(&pp) {
                    // adopted by the user's service manager, or the pid was reused by a younger process
                    Some(&j) => base_lower(&procs[j].name) == "systemd" || procs[j].start > p.start,
                    None => sys.process(Pid::from_u32(pp)).map(|q| q.start_time() > p.start).unwrap_or(true),
                },
            }
        });
        let exe_name = oldest.exe.as_ref().map(|e| file_name(e)).unwrap_or_else(|| oldest.name.clone());
        let unit = members.iter().find_map(|&i| procs[i].unit.clone());
        let win_service = members.iter().find_map(|&i| ctx.service_pids.get(&procs[i].pid).cloned());
        let startup = if oldest.system.is_some() {
            None
        } else {
            members.iter().find_map(|&i| {
                let p = &procs[i];
                let b = p.exe.as_ref().map(|e| base_lower(&e.to_string_lossy())).unwrap_or_else(|| base_lower(&p.name));
                ctx.bins.get(&b).copied()
            }).or_else(|| unit.as_ref().filter(|u| u.user).and_then(|u| ctx.units.get(&u.name).copied()))
        };
        let facts = Facts {
            system: oldest.system.is_some(),
            dev_runtime: is_dev_runtime(&exe_name),
            has_window: members.iter().any(|&i| procs[i].window),
            parent_dead,
            listening: !ports.is_empty(),
            startup: startup.is_some() || win_service.as_ref().map(|(_, i)| ctx.startup[*i].0.enabled).unwrap_or(false),
        };
        let path = if oldest.exe.is_none() { String::new() } else if cfg!(windows) || facts.dev_runtime {
            oldest.exe.as_ref().map(|e| e.to_string_lossy().to_string()).unwrap_or_default()
        } else {
            let (k, _) = group_key(oldest.exe.as_ref().map(|e| e.to_string_lossy().to_string()).as_deref(), &oldest.name, &oldest.args, false);
            k
        };
        gs.push(G { name: display, path, system: oldest.system, x, facts, members, ports, unit, win_service, startup });
    }

    // ── statistics on the user's apps, then the rules ──
    let user_metrics: Vec<Metrics> = gs.iter().filter(|g| g.system.is_none()).map(|g| g.x).collect();
    let base = Baseline::of(&user_metrics);
    let lim = Limits { ram: ram as f64, ghost_age };

    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    reg.clear();
    // startup items and services first: the apps point at them
    let mut startup_ids: Vec<u64> = vec![];
    let mut startup: Vec<StartupOut> = vec![];
    for (mut o, item, actions) in ctx.startup.into_iter() {
        o.id = register(&mut reg, Target::Item(item), actions);
        startup_ids.push(o.id);
        startup.push(o);
    }
    let mut services: Vec<StartupOut> = vec![];
    for (mut o, item, actions) in ctx.services.into_iter() {
        o.id = register(&mut reg, Target::Item(item), actions);
        services.push(o);
    }

    let mut out_groups: Vec<(f64, GroupOut)> = vec![];
    for g in gs {
        let z = base.z(&g.x);
        let fl = flags(&g.x, &z, &g.facts, &lim);
        let sev = severity(&fl, &g.x, lim.ram);
        // the system's apps: only the ones worth a look, and the biggest
        if g.system.is_some() && fl.len() <= 1 && g.x.w < 5.0 && g.x.m < 0.02 * lim.ram {
            continue;
        }
        let refs: Vec<ProcRef> = g.members.iter().map(|&i| {
            let p = &procs[i];
            ProcRef { pid: p.pid, start: p.start, exe: p.exe.clone(), name: p.name.clone() }
        }).collect();
        let member_pids: HashSet<u32> = g.members.iter().map(|&i| procs[i].pid).collect();
        let roots: Vec<ProcRef> = g.members.iter().zip(refs.iter()).filter(|(&i, _)| procs[i].ppid.map_or(true, |pp| !member_pids.contains(&pp))).map(|(_, r)| r.clone()).collect();
        let actions = proc_actions(&g.facts);
        let id = if actions.is_empty() { None } else { Some(register(&mut reg, Target::Procs { all: refs.clone(), roots }, actions.clone())) };
        let mut procs_out: Vec<ProcOut> = g.members.iter().zip(refs.iter()).map(|(&i, r)| {
            let p = &procs[i];
            let pid_id = if actions.is_empty() { None } else { Some(register(&mut reg, Target::Procs { all: vec![r.clone()], roots: vec![r.clone()] }, actions.clone())) };
            let cmd: String = p.args.iter().take(4).map(|a| a.as_str()).collect::<Vec<_>>().join(" ");
            ProcOut { id: pid_id, pid: p.pid, name: p.name.clone(), cmd: cmd.chars().take(160).collect(), x: p.x }
        }).collect();
        procs_out.sort_by(|a, b| (b.x.w + b.x.m / MB / 100.0).partial_cmp(&(a.x.w + a.x.m / MB / 100.0)).unwrap_or(std::cmp::Ordering::Equal));
        // the service it runs in
        let service = if let Some(u) = &g.unit {
            if u.user && !u.session && g.system.is_none() && safe_unit_name(&u.name) {
                let sid = register(&mut reg, Target::Item(Item::UserUnit(u.name.clone())), vec!["stop_service"]);
                Some(ServiceOut { id: Some(sid), name: u.name.clone(), admin: false })
            } else if !u.user {
                Some(ServiceOut { id: None, name: u.name.clone(), admin: true })
            } else {
                None
            }
        } else {
            g.win_service.as_ref().map(|(n, _)| ServiceOut { id: None, name: n.clone(), admin: true })
        };
        let startup_id = g.startup.map(|i| startup_ids[i]);
        let why_system = g.system.map(|w| if w != "session" && (g.unit.as_ref().map_or(false, |u| !u.user) || g.win_service.is_some()) { "service" } else { w });
        out_groups.push((sev, GroupOut {
            id,
            name: g.name,
            path: g.path,
            system: g.system.is_some(),
            why_system,
            flags: fl,
            x: g.x,
            z,
            ports: g.ports,
            service,
            startup_id,
            actions,
            procs: procs_out,
        }));
    }
    drop(reg);
    out_groups.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    // the system part is only informative: at most 30 rows
    let mut n_sys = 0;
    let groups: Vec<GroupOut> = out_groups.into_iter().map(|(_, g)| g).filter(|g| {
        if g.system {
            n_sys += 1;
            n_sys <= 30
        } else {
            true
        }
    }).collect();
    rep.report_force(&m("web.rs.p.done", &[]), Some(1.0));
    Ok(Breath {
        seconds: dt,
        cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        ram,
        available: sys.available_memory(),
        pressure: pressure(&sys),
        swap: Swap { total: sys.total_swap(), used: sys.used_swap() },
        last_oom: ctx.oom,
        groups,
        startup,
        services,
    })
}

// ───────────────────────── actions ─────────────────────────

/// The process is still the one observed (same start, same program), the user's and not SuriClean.
fn verify(r: &ProcRef) -> Result<(), String> {
    let me = std::process::id();
    if r.pid <= 4 || r.pid == me {
        return Err(m("web.rs.breath.refused", &[&r.name]));
    }
    let mut sys = System::new();
    let kind = ProcessRefreshKind::new().with_exe(UpdateKind::Always).with_user(UpdateKind::Always);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[Pid::from_u32(r.pid), Pid::from_u32(me)]), true, kind);
    let Some(p) = sys.process(Pid::from_u32(r.pid)) else { return Err(m("web.rs.breath.gone", &[&r.name])) };
    if p.start_time() != r.start {
        return Err(m("web.rs.breath.gone", &[&r.name]));
    }
    if let Some(e) = &r.exe {
        if p.exe().map(|x| x != e.as_path()).unwrap_or(false) {
            return Err(m("web.rs.breath.gone", &[&r.name]));
        }
    }
    let mine = sys.process(Pid::from_u32(me)).and_then(|q| q.user_id()).zip(p.user_id()).map(|(a, b)| a == b).unwrap_or(false);
    #[cfg(unix)]
    let root = p.user_id().map(|u| **u == 0).unwrap_or(true);
    #[cfg(not(unix))]
    let root = false;
    if !mine || root || session_essential(&p.name().to_string_lossy(), p.exe()) {
        return Err(m("web.rs.breath.refused", &[&r.name]));
    }
    Ok(())
}

fn alive(r: &ProcRef) -> bool {
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[Pid::from_u32(r.pid)]), true, ProcessRefreshKind::new());
    sys.process(Pid::from_u32(r.pid)).map(|p| p.start_time() == r.start).unwrap_or(false)
}

fn signal(r: &ProcRef, force: bool) -> bool {
    #[cfg(unix)]
    {
        let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
        unsafe { libc::kill(r.pid as libc::pid_t, sig) == 0 }
    }
    #[cfg(windows)]
    {
        let pid = r.pid.to_string();
        if force { ok_status("taskkill", &["/F", "/PID", &pid]) } else { ok_status("taskkill", &["/PID", &pid]) }
    }
}

fn act_procs(all: &[ProcRef], roots: &[ProcRef], force: bool) -> ActOut {
    // «Chiudi» asks the main processes (their helpers follow); «Forza chiusura» stops them all
    let list = if force { all } else { roots };
    let mut done = 0;
    let mut failed: Vec<String> = vec![];
    let mut refused: Option<String> = None;
    for r in list {
        match verify(r) {
            Err(e) => {
                if refused.is_none() && !alive(r) {
                    continue; // already gone: nothing to do
                }
                refused.get_or_insert(e);
            }
            Ok(()) => {
                if signal(r, force) {
                    done += 1;
                } else {
                    failed.push(r.name.clone());
                }
            }
        }
    }
    let name = list.first().map(|r| r.name.clone()).unwrap_or_default();
    if done == 0 && failed.is_empty() && refused.is_none() {
        return ActOut { ok: true, message: m("web.rs.breath.gone", &[&name]), enabled: None };
    }
    if let Some(e) = refused.filter(|_| done == 0) {
        return ActOut { ok: false, message: e, enabled: None };
    }
    if done == 0 {
        let key = if force || cfg!(not(windows)) { "web.rs.breath.not_closed" } else { "web.rs.breath.needs_force" };
        return ActOut { ok: false, message: m(key, &[&failed.join(", ")]), enabled: None };
    }
    ActOut { ok: true, message: m(if force { "web.rs.breath.forced" } else { "web.rs.breath.asked" }, &[&name]), enabled: None }
}

fn done(ok: bool, key_ok: &str, key_ko: &str, name: &str, enabled: Option<bool>) -> ActOut {
    if ok {
        ActOut { ok: true, message: m(key_ok, &[name]), enabled }
    } else {
        ActOut { ok: false, message: m(key_ko, &[name]), enabled: None }
    }
}

#[cfg(not(windows))]
fn act_item(item: &Item, action: &str) -> Result<ActOut, String> {
    match (item, action) {
        (Item::Autostart(n), "disable_startup" | "enable_startup") => {
            if n.contains('/') || n.contains("..") || !n.ends_with(".desktop") {
                return Err(m("web.rs.breath.refused", &[n]));
            }
            let (ud, sd) = autostart_dirs();
            let (up, sp) = (ud.join(n), sd.join(n));
            if action == "disable_startup" {
                let res = if let Ok(t) = std::fs::read_to_string(&up) {
                    std::fs::write(&up, hide_desktop(&t, "X-SuriClean-Hidden"))
                } else {
                    let t = std::fs::read_to_string(&sp).map_err(|e| e.to_string())?;
                    std::fs::create_dir_all(&ud).and_then(|_| std::fs::write(&up, hide_desktop(&t, "X-SuriClean-Copy")))
                };
                Ok(done(res.is_ok(), "web.rs.breath.startup_off", "web.rs.breath.failed", n, Some(false)))
            } else {
                let t = std::fs::read_to_string(&up).map_err(|e| e.to_string())?;
                if !t.contains("X-SuriClean-") {
                    return Err(m("web.rs.breath.refused", &[n]));
                }
                let res = if t.contains("X-SuriClean-Copy") && sp.exists() { std::fs::remove_file(&up) } else { std::fs::write(&up, unhide_desktop(&t)) };
                Ok(done(res.is_ok(), "web.rs.breath.startup_on", "web.rs.breath.failed", n, Some(true)))
            }
        }
        (Item::UserUnit(u), _) => {
            if !safe_unit_name(u) {
                return Err(m("web.rs.breath.refused", &[u]));
            }
            let verb = match action { "stop_service" => "stop", "disable_startup" => "disable", "enable_startup" => "enable", _ => return Err(m("web.rs.breath.refused", &[u])) };
            let ok = ok_status("systemctl", &["--user", verb, "--", u]);
            if ok && verb != "stop" {
                record_set_unit(u, verb == "disable");
            }
            let key = match verb { "stop" => "web.rs.breath.stopped", "disable" => "web.rs.breath.startup_off", _ => "web.rs.breath.startup_on" };
            Ok(done(ok, key, "web.rs.breath.failed", u, match verb { "disable" => Some(false), "enable" => Some(true), _ => None }))
        }
        (Item::SysUnit(u), "stop_service") => {
            if !safe_unit_name(u) {
                return Err(m("web.rs.breath.refused", &[u]));
            }
            let work = scan::private_dir()?;
            let ran = scan::run_elevated(&work, &[format!("systemctl stop -- {}", scan::shell_quote(u))]);
            let _ = std::fs::remove_dir_all(&work);
            ran?;
            let active = run_out("systemctl", &["is-active", "--", u], 8).map(|s| s.trim() == "active").unwrap_or(false);
            Ok(done(!active, "web.rs.breath.stopped", "web.rs.breath.failed", u, None))
        }
        _ => Err(m("web.rs.breath.refused", &[action])),
    }
}

#[cfg(windows)]
fn act_item(item: &Item, action: &str) -> Result<ActOut, String> {
    let ps_line = |script: &str| format!("powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {}", ps_encoded(script));
    match (item, action) {
        (Item::WinRun { hklm, name }, "disable_startup" | "enable_startup") => {
            let disable = action == "disable_startup";
            let script = ps_move_run(if *hklm { "HKLM" } else { "HKCU" }, name, disable);
            if *hklm {
                let work = scan::private_dir()?;
                let ran = scan::run_elevated(&work, &[ps_line(&script)]);
                let _ = std::fs::remove_dir_all(&work);
                ran?;
            } else {
                let enc = ps_encoded(&script);
                ok_status("powershell", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &enc]);
            }
            // check where the value is now
            let key = if disable { DISABLED_RUN_KEY } else { RUN_KEY };
            let check = format!("$k=Get-Item -LiteralPath {}\nConvertTo-Json -Compress -InputObject @([bool]($k -and ($k.GetValueNames() -contains {})))",
                ps_quote(&format!("{}:\\{}", if *hklm { "HKLM" } else { "HKCU" }, key)), ps_quote(name));
            let ok = powershell_json(&check).and_then(|v| v.as_array().and_then(|a| a.first()).and_then(|b| b.as_bool())).unwrap_or(false);
            Ok(done(ok, if disable { "web.rs.breath.startup_off" } else { "web.rs.breath.startup_on" }, "web.rs.breath.failed", name, Some(!disable)))
        }
        (Item::WinFolder(n), "disable_startup" | "enable_startup") => {
            if n.contains('/') || n.contains('\\') || n.contains("..") {
                return Err(m("web.rs.breath.refused", &[n]));
            }
            let (Some(sf), Some(sp)) = (startup_folder(), startup_spare()) else { return Err(m("web.rs.breath.failed", &[n])) };
            let disable = action == "disable_startup";
            let (from, to) = if disable { (sf.join(n), sp.join(n)) } else { (sp.join(n), sf.join(n)) };
            if let Some(d) = to.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let ok = !to.exists() && std::fs::rename(&from, &to).is_ok();
            Ok(done(ok, if disable { "web.rs.breath.startup_off" } else { "web.rs.breath.startup_on" }, "web.rs.breath.failed", n, Some(!disable)))
        }
        (Item::WinService(s), "stop_service" | "disable_startup" | "enable_startup") => {
            if !safe_service_name(s) {
                return Err(m("web.rs.breath.refused", &[s]));
            }
            let q = scan::shell_quote(s);
            let line = match action {
                "stop_service" => format!("sc stop {}", q),
                "disable_startup" => format!("sc config {} start= demand", q),
                _ => format!("sc config {} start= {}", q, if record_service_mode(s).as_deref() == Some("delayed-auto") { "delayed-auto" } else { "auto" }),
            };
            let work = scan::private_dir()?;
            let ran = scan::run_elevated(&work, &[line]);
            let _ = std::fs::remove_dir_all(&work);
            ran?;
            let after = win_service_state(s);
            match action {
                "stop_service" => Ok(done(after.as_ref().map_or(false, |(st, _)| st != "Running"), "web.rs.breath.stopped", "web.rs.breath.failed", s, None)),
                "disable_startup" => {
                    let ok = after.as_ref().map_or(false, |(_, md)| md == "Manual");
                    if ok {
                        // remember how it started, to put it back
                        let delayed = powershell_json(&format!("ConvertTo-Json -Compress -InputObject @([bool](Get-CimInstance Win32_Service -Filter (\"Name='\" + {} + \"'\")).DelayedAutoStart)", ps_quote(s)))
                            .and_then(|v| v.as_array().and_then(|a| a.first()).and_then(|b| b.as_bool())).unwrap_or(false);
                        record_set_service(s, Some(if delayed { "delayed-auto" } else { "auto" }));
                    }
                    Ok(done(ok, "web.rs.breath.startup_off", "web.rs.breath.failed", s, Some(false)))
                }
                _ => {
                    let ok = after.as_ref().map_or(false, |(_, md)| md == "Automatic" || md == "AutomaticDelayedStart");
                    if ok {
                        record_set_service(s, None);
                    }
                    Ok(done(ok, "web.rs.breath.startup_on", "web.rs.breath.failed", s, Some(true)))
                }
            }
        }
        _ => Err(m("web.rs.breath.refused", &[action])),
    }
}

/// Does `action` on what the last sample registered as `id`.
pub fn act(id: u64, action: &str) -> Result<ActOut, String> {
    let (target, allowed) = {
        let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        let Some(e) = reg.get(&id) else { return Err(m("web.rs.breath.stale", &[])) };
        (e.target.clone(), e.actions.contains(&action))
    };
    if !allowed {
        return Err(m("web.rs.breath.refused", &[action]));
    }
    match target {
        Target::Procs { all, roots } => match action {
            "close" => Ok(act_procs(&all, &roots, false)),
            "force" => Ok(act_procs(&all, &roots, true)),
            _ => Err(m("web.rs.breath.refused", &[action])),
        },
        Target::Item(item) => {
            let res = act_item(&item, action)?;
            // a switched off item can be switched back on (and the other way round)
            if res.ok {
                if let Some(on) = res.enabled {
                    if let Ok(mut reg) = registry().lock() {
                        if let Some(e) = reg.get_mut(&id) {
                            e.actions.retain(|a| *a != "disable_startup" && *a != "enable_startup");
                            e.actions.push(if on { "disable_startup" } else { "enable_startup" });
                        }
                    }
                }
            }
            Ok(res)
        }
    }
}

// ───────────────────────── tests ─────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    const GB: f64 = 1024.0 * MB;

    /// A quiet machine: 30 apps idling with 60–180 MB.
    fn quiet() -> Vec<Metrics> {
        (0..30).map(|i| Metrics { e: 3600.0 * (1 + i % 5) as f64, l: 0.2 + (i % 4) as f64 * 0.3, l_known: true, w: (i % 3) as f64 * 0.4, m: (60.0 + (i * 7 % 120) as f64) * MB, g: 0.0 }).collect()
    }
    fn lim() -> Limits {
        Limits { ram: 16.0 * GB, ghost_age: GHOST_AGE }
    }
    fn check(x: Metrics, f: Facts) -> Vec<&'static str> {
        let mut all = quiet();
        all.push(x);
        let b = Baseline::of(&all);
        flags(&x, &b.z(&x), &f, &lim())
    }

    #[test]
    fn statistics() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), 2.5);
        assert_eq!(median(&[]), 0.0);
        let v = [1.0, 1.0, 2.0, 2.0, 4.0, 6.0, 9.0];
        assert_eq!(mad(&v, median(&v)), 1.0);
        // one crazy app does not move the median nor the MAD
        let r = Robust::of(&[1.0, 1.0, 1.0, 1.0, 400.0], 0.5);
        assert_eq!(r.med, 1.0);
        assert!(r.z(400.0) > 100.0);
        // MAD floor
        assert!((Robust::of(&[0.0, 0.0, 0.0], 0.5).z(1.4826 * 0.5 * 3.5) - 3.5).abs() < 1e-9);
    }

    #[test]
    fn burns_cpu() {
        let x = Metrics { e: 3600.0, l: 95.0, l_known: true, w: 98.0, m: 20.0 * MB, g: 0.0 };
        assert!(check(x, Facts::default()).contains(&"cpu"));
    }

    #[test]
    fn short_peak_of_a_new_app_is_not_cpu() {
        // opened 40 s ago and working hard while it loads
        let x = Metrics { e: 40.0, l: 70.0, l_known: true, w: 95.0, m: 300.0 * MB, g: 30.0 * MB };
        assert!(!check(x, Facts::default()).contains(&"cpu"));
        // a short peak of an old, usually quiet app: W high but L low
        let y = Metrics { e: 86400.0, l: 2.0, l_known: true, w: 80.0, m: 300.0 * MB, g: 0.0 };
        assert!(!check(y, Facts::default()).contains(&"cpu"));
    }

    #[test]
    fn old_with_high_lifetime_cpu() {
        // on for 2 days at 55 % of a core, quiet right now
        let x = Metrics { e: 2.0 * 86400.0, l: 55.0, l_known: true, w: 3.0, m: 200.0 * MB, g: 0.0 };
        assert!(check(x, Facts::default()).contains(&"cpu"));
        // the same for 5 minutes only: not yet
        let y = Metrics { e: 300.0, ..x };
        assert!(!check(y, Facts::default()).contains(&"cpu"));
    }

    #[test]
    fn unknown_lifetime_cpu_does_not_fire() {
        let x = Metrics { e: 9000.0, l: 0.0, l_known: false, w: 99.0, m: 20.0 * MB, g: 0.0 };
        assert!(!check(x, Facts::default()).contains(&"cpu"));
    }

    #[test]
    fn anomalous_memory() {
        // 1.2 GB on 16 GB (7.5 %) among apps of 60–180 MB: an outlier above 5 %
        let x = Metrics { e: 7200.0, l: 1.0, l_known: true, w: 1.0, m: 1.2 * GB, g: 0.0 };
        assert!(check(x, Facts::default()).contains(&"mem"));
        // over 10 % of the RAM: always
        let y = Metrics { m: 1.8 * GB, ..x };
        assert!(check(y, Facts::default()).contains(&"mem"));
        // 400 MB: normal
        let z = Metrics { m: 400.0 * MB, ..x };
        assert!(!check(z, Facts::default()).contains(&"mem"));
    }

    #[test]
    fn growing_memory() {
        let x = Metrics { e: 7200.0, l: 1.0, l_known: true, w: 1.0, m: 800.0 * MB, g: 60.0 * MB };
        assert!(check(x, Facts::default()).contains(&"grow"));
        let y = Metrics { g: 30.0 * MB, ..x };
        assert!(!check(y, Facts::default()).contains(&"grow"));
    }

    #[test]
    fn forgotten_node() {
        // node orphan, on for 13 h, listening on a port
        let x = Metrics { e: 13.0 * 3600.0, l: 0.1, l_known: true, w: 0.0, m: 90.0 * MB, g: 0.0 };
        let f = Facts { dev_runtime: true, parent_dead: true, listening: true, ..Default::default() };
        assert!(check(x, f).contains(&"ghost"));
        // only 2 h: not forgotten yet
        assert!(!check(Metrics { e: 7200.0, ..x }, f).contains(&"ghost"));
        // with a window, or not a runtime: no
        assert!(!check(x, Facts { has_window: true, ..f }).contains(&"ghost"));
        assert!(!check(x, Facts { dev_runtime: false, ..f }).contains(&"ghost"));
        // its parent is alive and it listens on nothing: no
        assert!(!check(x, Facts { parent_dead: false, listening: false, ..f }).contains(&"ghost"));
        assert!(is_dev_runtime("node") && is_dev_runtime("python3.12") && is_dev_runtime("node.exe") && !is_dev_runtime("code-insiders"));
    }

    #[test]
    fn system_process_has_no_actions() {
        let x = Metrics { e: 9000.0, l: 90.0, l_known: true, w: 99.0, m: 20.0 * MB, g: 0.0 };
        let f = Facts { system: true, dev_runtime: true, parent_dead: true, listening: true, ..Default::default() };
        let fl = check(Metrics { e: 13.0 * 3600.0, ..x }, f);
        assert!(fl.contains(&"system"));
        assert!(fl.contains(&"cpu"), "still explained");
        assert!(!fl.contains(&"ghost"), "the system's daemons are not forgotten");
        assert!(proc_actions(&f).is_empty());
        assert_eq!(proc_actions(&Facts::default()), vec!["close", "force"]);
    }

    #[test]
    fn grouping() {
        let a = |s: &str| s.to_string();
        let (k1, n1) = group_key(Some("/usr/share/code-insiders/code-insiders"), "code-insiders", &[a("/usr/share/code-insiders/code-insiders"), a("--type=renderer")], false);
        let (k2, _) = group_key(Some("/usr/share/code-insiders/chrome_crashpad_handler"), "chrome_crashpad", &[], false);
        assert_eq!(k1, k2);
        assert_eq!(n1, "code-insiders");
        let (k3, _) = group_key(Some("/usr/bin/cat"), "cat", &[], false);
        let (k4, _) = group_key(Some("/usr/bin/yes"), "yes", &[], false);
        assert_ne!(k3, k4);
        let (k5, n5) = group_key(Some("/usr/bin/node"), "node", &[a("node"), a("--inspect"), a("/home/u/app/server.js")], false);
        let (k6, _) = group_key(Some("/usr/bin/node"), "node", &[a("node"), a("/home/u/mcp/index.js")], false);
        assert_ne!(k5, k6);
        assert_eq!(n5, "node server.js");
        let (_, n7) = group_key(Some("/usr/local/bin/python3"), "python3", &[a("python3"), a("-m"), a("http.server"), a("8765")], false);
        assert_eq!(n7, "python3 -m http.server");
        let (k8, n8) = group_key(Some("C:\\Program Files\\App\\App.exe"), "App.exe", &[], true);
        assert_eq!(k8, "c:\\program files\\app\\app.exe");
        assert_eq!(n8, "App");
        let (k9, _) = group_key(None, "kworker/0:1", &[], false);
        assert_eq!(k9, "name:kworker");
    }

    #[test]
    fn oom_labels_and_commands() {
        assert_eq!(unit_label("/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-code\\x2dinsiders-12345.scope"), "code-insiders");
        assert_eq!(unit_label("/user.slice/user-1000.slice/user@1000.service/app.slice/snap.firefox.firefox-1234.scope"), "firefox");
        assert_eq!(command_bin("env BAMF_DESKTOP_FILE_HINT=x /snap/bin/slack -u"), "slack");
        assert_eq!(command_bin("\"C:\\Program Files\\Discord\\Update.exe\" --processStart Discord.exe"), "update");
    }

    #[test]
    fn desktop_hidden_round_trip() {
        let t = "[Desktop Entry]\nName=Foo\nExec=foo\n\n[Desktop Action x]\nName=X\n";
        let h = hide_desktop(t, "X-SuriClean-Hidden");
        assert!(h.contains("Hidden=true\nX-SuriClean-Hidden=true\n[Desktop Action x]") || h.contains("Hidden=true\nX-SuriClean-Hidden=true\n\n") || h.contains("X-SuriClean-Hidden=true"));
        assert_eq!(desktop_value_test(&h, "Hidden"), Some("true".into()));
        let back = unhide_desktop(&h);
        assert!(!back.contains("Hidden=") && back.contains("Exec=foo"));
    }

    fn desktop_value_test(text: &str, key: &str) -> Option<String> {
        let mut in_entry = false;
        for l in text.lines() {
            let t = l.trim();
            if t.starts_with('[') {
                in_entry = t == "[Desktop Entry]";
                continue;
            }
            if in_entry {
                if let Some(v) = t.strip_prefix(key).and_then(|r| r.strip_prefix('=')) {
                    return Some(v.to_string());
                }
            }
        }
        None
    }

    /// Real processes (as a normal user): cargo test --release -- --ignored
    #[cfg(unix)]
    #[test]
    #[ignore]
    fn live_close_and_force() {
        use std::sync::atomic::AtomicBool;
        static NO: AtomicBool = AtomicBool::new(false);
        let rep = Reporter::new(std::sync::Arc::new(|_: String, _: Option<f64>| {}), &NO);
        // orphans (not children of this test, which counts as SuriClean)
        let spawn = |what: &str| -> u32 {
            let o = std::process::Command::new("sh").arg("-c").arg(format!("{} >/dev/null 2>&1 & echo $!", what)).output().unwrap();
            String::from_utf8_lossy(&o.stdout).trim().parse().unwrap()
        };
        let a = spawn("sleep 301");
        let b = spawn("sh -c 'trap \"\" TERM; while :; do sleep 1; done'");
        let br = sample(2.0, &rep, GHOST_AGE).unwrap();
        let find = |pid: u32| br.groups.iter().flat_map(|g| g.procs.iter()).find(|p| p.pid == pid).and_then(|p| p.id);
        let (ia, ib) = (find(a).expect("sleep registered"), find(b).expect("sh registered"));
        assert!(act(ia, "nonsense").is_err());
        let r = act(ia, "close").unwrap();
        assert!(r.ok, "{}", r.message);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!std::path::Path::new(&format!("/proc/{}", a)).exists() || std::fs::read_to_string(format!("/proc/{}/stat", a)).map(|s| s.contains(") Z")).unwrap_or(true));
        assert!(act(ib, "close").unwrap().ok);
        std::thread::sleep(Duration::from_millis(300));
        assert!(std::path::Path::new(&format!("/proc/{}", b)).exists(), "ignores SIGTERM");
        assert!(act(ib, "force").unwrap().ok);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!std::path::Path::new(&format!("/proc/{}", b)).exists() || std::fs::read_to_string(format!("/proc/{}/stat", b)).map(|s| s.contains(") Z")).unwrap_or(true));
        // a stale id (the pid is gone)
        let again = act(ib, "force").unwrap();
        assert!(again.ok);
        // the system's processes are never registered
        assert!(br.groups.iter().filter(|g| g.system).all(|g| g.id.is_none() && g.procs.iter().all(|p| p.id.is_none())));
    }

    #[test]
    fn base64_matches() {
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"M"), "TQ==");
    }
}
