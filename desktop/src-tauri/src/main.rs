// SuriClean for Windows and Linux (Tauri). The macOS version is native SwiftUI.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod breath;
mod scan;

use scan::{Item, Reporter};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter};

static CANCEL: AtomicBool = AtomicBool::new(false);

/// What the scans handed to the page, by id: the administrator steps (paths removed as root,
/// commands) are taken from here and never from the page, so a script injected in the webview
/// cannot make root run something else.
struct Issued {
    path: String,
    admin: bool,
    cmd: Option<String>,
    extra: Vec<String>,
}

fn issued() -> &'static std::sync::Mutex<std::collections::HashMap<u64, Issued>> {
    static M: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u64, Issued>>> = std::sync::OnceLock::new();
    M.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn remember(items: &[Item]) {
    if let Ok(mut m) = issued().lock() {
        for it in items.iter().filter(|it| it.admin || it.cmd.is_some()) {
            m.insert(it.id, Issued { path: it.path.clone(), admin: it.admin, cmd: it.cmd.clone(), extra: it.extra.clone() });
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DiskInfo {
    total: u64,
    free: u64,
}

#[derive(Serialize, Clone)]
struct Progress {
    text: String,
    progress: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrashReq {
    id: u64,
    path: String,
    name: String,
    size: u64,
    #[serde(default)]
    extra: Vec<String>,
    #[serde(default)]
    copy_text: Option<String>,
    #[serde(default)]
    admin: bool,
    #[serde(default)]
    cmd: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TrashOutcome {
    removed: Vec<u64>,
    bytes: u64,
    failed: Vec<String>,
    repo_log: Option<String>,
}

fn reporter(app: &AppHandle) -> Reporter {
    let app = app.clone();
    Reporter::new(
        Arc::new(move |text: String, progress: Option<f64>| {
            let _ = app.emit("suri-progress", Progress { text, progress });
        }),
        &CANCEL,
    )
}

#[tauri::command]
fn platform() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

#[tauri::command]
fn disk_info() -> DiskInfo {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut best: Option<(usize, u64, u64)> = None;
    for d in disks.list() {
        let mp = d.mount_point();
        if home.starts_with(mp) {
            let len = mp.as_os_str().len();
            if best.map_or(true, |b| len > b.0) {
                best = Some((len, d.total_space(), d.available_space()));
            }
        }
    }
    let (_, total, free) = best.unwrap_or((0, 0, 0));
    DiskInfo { total, free }
}

#[tauri::command]
fn has_git() -> bool {
    scan::git_available()
}

#[tauri::command]
async fn scan_category(app: AppHandle, category: String) -> Result<Vec<Item>, String> {
    CANCEL.store(false, Ordering::SeqCst);
    let rep = reporter(&app);
    let items = tauri::async_runtime::spawn_blocking(move || scan::scan(&category, &rep))
        .await
        .map_err(|e| e.to_string())?;
    remember(&items);
    Ok(items)
}

#[tauri::command]
fn cancel_scan() {
    CANCEL.store(true, Ordering::SeqCst);
}

#[tauri::command]
fn invalidate_index() {
    scan::invalidate_index();
}

#[tauri::command]
async fn trash_items(app: AppHandle, mut items: Vec<TrashReq>, repo_header: Option<String>) -> Result<TrashOutcome, String> {
    CANCEL.store(false, Ordering::SeqCst);
    let rep = reporter(&app);
    // administrator steps only as the scan issued them
    let mut refused: Vec<String> = vec![];
    {
        let m = issued().lock().unwrap_or_else(|e| e.into_inner());
        items.retain_mut(|it| match m.get(&it.id) {
            Some(i) if i.path == it.path => {
                it.admin = i.admin;
                it.cmd = i.cmd.clone();
                it.extra = i.extra.clone();
                true
            }
            _ if it.admin || it.cmd.is_some() => { refused.push(it.name.clone()); false }
            _ => { it.admin = false; it.cmd = None; true }
        });
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut out = TrashOutcome { removed: vec![], bytes: 0, failed: refused, repo_log: None };
        let mut log: Vec<String> = vec![];
        let n = items.len().max(1);
        let mut admin: Vec<&TrashReq> = vec![];
        for (i, it) in items.iter().enumerate() {
            if rep.cancelled() {
                break;
            }
            if it.admin || it.cmd.is_some() {
                admin.push(it);
                continue;
            }
            rep.report_force(&it.name, Some(i as f64 / n as f64));
            let p = Path::new(&it.path);
            if !p.exists() {
                out.removed.push(it.id);
                continue;
            }
            match trash::delete(p) {
                Ok(_) => {
                    for e in &it.extra {
                        let ep = Path::new(e);
                        if ep.exists() {
                            let _ = trash::delete(ep);
                        }
                    }
                    out.removed.push(it.id);
                    out.bytes += it.size;
                    if let Some(c) = &it.copy_text {
                        log.push(format!("# {}\n{}", it.path, c));
                    }
                }
                Err(_) => out.failed.push(it.name.clone()),
            }
        }
        if !admin.is_empty() && !rep.cancelled() {
            rep.report_force(&scan::m("web.rs.p.one_password", &[&admin.len().to_string()]), Some(0.85));
            match scan::private_dir() {
                Err(e) => out.failed.push(e),
                Ok(work) => {
            let done = work.join("done.txt");
            let dq = scan::shell_quote(&done.to_string_lossy());
            let mut lines: Vec<String> = vec![];
            for it in &admin {
                if let Some(c) = &it.cmd {
                    lines.push(format!("{} && echo {} >> {}", c, it.id, dq));
                } else {
                    for p in std::iter::once(&it.path).chain(it.extra.iter()) {
                        lines.push(scan::delete_line(Path::new(p)));
                    }
                }
            }
            let ran = scan::run_elevated(&work, &lines);
            match ran {
                Ok(()) => {
                    let ok_cmds: Vec<u64> = std::fs::read_to_string(&done).unwrap_or_default()
                        .lines().filter_map(|l| l.trim().parse().ok()).collect();
                    for it in &admin {
                        let gone = if it.cmd.is_some() { ok_cmds.contains(&it.id) } else { !Path::new(&it.path).exists() };
                        if gone {
                            out.removed.push(it.id);
                            out.bytes += it.size;
                        } else {
                            out.failed.push(it.name.clone());
                        }
                    }
                }
                Err(e) => out.failed.push(e),
            }
            let _ = std::fs::remove_dir_all(&work);
                }
            }
        }
        if !log.is_empty() {
            out.repo_log = scan::append_repo_log(&log, repo_header.as_deref());
        }
        rep.report_force(&scan::m("web.rs.p.done", &[]), Some(1.0));
        out
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn trash_size() -> u64 {
    tauri::async_runtime::spawn_blocking(scan::trash_size).await.unwrap_or(0)
}

#[tauri::command]
async fn empty_trash() -> Result<u64, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let before = scan::trash_size();
        scan::empty_trash()?;
        let after = scan::trash_size();
        Ok(before.saturating_sub(after))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn existing(paths: Vec<String>) -> Vec<bool> {
    paths.iter().map(|p| Path::new(p).exists()).collect()
}

#[tauri::command]
fn reveal(path: String) {
    scan::reveal(Path::new(&path));
}

#[tauri::command]
fn open_folder(path: String) {
    scan::open_path(Path::new(&path));
}

#[tauri::command]
fn open_url(url: String) {
    if url.starts_with("https://") {
        scan::open_url(&url);
    }
}

/// Where the accepted terms/privacy version is kept (source of truth for the consent, legal/README.md).
fn legal_file() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("SuriClean").join("legal-accepted.txt"))
}

/// The version of the terms the user accepted ("" if never).
#[tauri::command]
fn legal_accepted() -> String {
    legal_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|s| s.lines().next().map(|l| l.trim().to_string()))
        .unwrap_or_default()
}

/// Remembers that the user accepted this version of the terms and privacy policy.
#[tauri::command]
fn legal_accept(version: String) -> bool {
    let Some(f) = legal_file() else { return false };
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let when = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    std::fs::write(f, format!("{}\naccepted-at-unix: {}\n", version.trim(), when)).is_ok()
}

/// «Esci» in the consent window: the app closes without doing anything.
#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

/// Downloads the new installer from GitHub and starts it.
/// Windows: runs the NSIS setup in passive mode and relaunches. Linux AppImage: swaps the file in place.
/// Linux .deb: saves the package in Downloads and opens it with the software installer.
#[tauri::command]
async fn install_update(app: AppHandle, url: String, kind: String) -> Result<String, String> {
    // only SuriClean's own release files (GitHub then redirects to its download server)
    if !url.to_ascii_lowercase().starts_with("https://github.com/marketto/suriclean/releases/download/") || url.contains("..") {
        return Err(scan::m("web.rs.err.bad_url", &[]));
    }
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<(PathBuf, bool), String> {
        let resp = ureq::get(&url).set("User-Agent", "SuriClean").call().map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut resp.into_reader(), &mut bytes).map_err(|e| e.to_string())?;
        match kind.as_str() {
            "windows" => {
                let p = std::env::temp_dir().join("SuriClean-Windows-Setup.exe");
                std::fs::write(&p, &bytes).map_err(|e| e.to_string())?;
                std::process::Command::new(&p).args(["/P", "/R"]).spawn().map_err(|e| e.to_string())?;
                Ok((p, true))
            }
            "appimage" => {
                let current = PathBuf::from(std::env::var("APPIMAGE").map_err(|_| scan::m("web.rs.err.not_appimage", &[]))?);
                let tmp = current.with_extension("new");
                std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
                }
                std::fs::rename(&tmp, &current).map_err(|e| e.to_string())?;
                std::process::Command::new(&current).spawn().map_err(|e| e.to_string())?;
                Ok((current, true))
            }
            _ => {
                let dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
                let p = dir.join("SuriClean-Linux.deb");
                std::fs::write(&p, &bytes).map_err(|e| e.to_string())?;
                scan::open_path(&p);
                Ok((p, false))
            }
        }
    })
    .await
    .map_err(|e| e.to_string())??;
    if result.1 {
        let a = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(600));
            a.exit(0);
        });
    }
    Ok(result.0.to_string_lossy().to_string())
}

#[tauri::command]
fn install_kind() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if std::env::var("APPIMAGE").is_ok() {
        "appimage"
    } else {
        "deb"
    }
}

/// The app started by itself as administrator: scan, write JSON, quit (no window).
/// The elevated copy of SuriClean: it scans, writes what it is doing to `progress.txt` next to
/// `out` (read by the app, which cannot get events from a root process) and stops as soon as the
/// app creates `stop` there.
fn elevated_main(cats: &str, out: &str) {
    let dir = Path::new(out).parent().map(Path::to_path_buf).unwrap_or_default();
    let progress = dir.join("progress.txt");
    let stop = dir.join("stop");
    let rep = Reporter::new(
        Arc::new(move |text: String, _: Option<f64>| {
            if stop.exists() {
                CANCEL.store(true, Ordering::SeqCst);
            }
            let tmp = progress.with_extension("tmp");
            if std::fs::write(&tmp, &text).is_ok() {
                let _ = std::fs::rename(&tmp, &progress);
            }
        }),
        &CANCEL,
    );
    let mut res: std::collections::HashMap<String, Vec<Item>> = std::collections::HashMap::new();
    for c in cats.split(',').filter(|c| !c.is_empty()) {
        if rep.cancelled() {
            break;
        }
        res.insert(c.to_string(), scan::scan(c, &rep));
    }
    if rep.cancelled() {
        res.clear();
    }
    if let Ok(json) = serde_json::to_string(&res) {
        let _ = std::fs::write(out, json);
    }
}

/// ONE administrator prompt (UAC / pkexec): runs SuriClean itself elevated on the given zones.
#[tauri::command]
async fn elevated_scan(app: AppHandle, categories: Vec<String>) -> Result<std::collections::HashMap<String, Vec<Item>>, String> {
    let rep = reporter(&app);
    let rep_watch = reporter(&app);
    tauri::async_runtime::spawn_blocking(move || {
        rep.report_force(&scan::m("web.rs.p.waiting_password", &[]), None);
        let work = scan::private_dir()?;
        let out = work.join("scan.json");
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let q = |s: &str| scan::shell_quote(s);
        // only the zones the elevated scan knows: nothing from the page reaches the root command line
        const KNOWN: [&str; 2] = ["diskMapFull", "systemAreas"];
        if categories.is_empty() || categories.iter().any(|c| !KNOWN.contains(&c.as_str())) {
            let _ = std::fs::remove_dir_all(&work);
            return Err(scan::m("web.rs.err.admin_failed", &[]));
        }
        let cats = categories.join(",");
        let line = match std::env::var("APPIMAGE") {
            Ok(img) if !cfg!(windows) => format!("env APPIMAGE_EXTRACT_AND_RUN=1 {} --elevated-scan {} {}", q(&img), cats, q(&out.to_string_lossy())),
            _ => format!("{} --elevated-scan {} {}", q(&exe.to_string_lossy()), cats, q(&out.to_string_lossy())),
        };
        // while the root copy works: show its progress, pass on «Annulla»
        CANCEL.store(false, Ordering::SeqCst);
        let finished = Arc::new(AtomicBool::new(false));
        let watcher = {
            let (finished, work, rep) = (finished.clone(), work.clone(), rep_watch);
            std::thread::spawn(move || {
                let mut last = String::new();
                while !finished.load(Ordering::SeqCst) {
                    if CANCEL.load(Ordering::SeqCst) {
                        let _ = std::fs::write(work.join("stop"), b"1");
                    }
                    if let Ok(t) = std::fs::read_to_string(work.join("progress.txt")) {
                        if !t.is_empty() && t != last {
                            rep.report_force(&t, None);
                            last = t;
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
            })
        };
        let ran = scan::run_elevated(&work, &[line]);
        finished.store(true, Ordering::SeqCst);
        let _ = watcher.join();
        let text = std::fs::read_to_string(&out);
        let _ = std::fs::remove_dir_all(&work);
        ran?;
        rep.report_force(&scan::m("web.rs.p.reading_admin", &[]), None);
        let text = text.map_err(|_| scan::m("web.rs.err.admin_failed", &[]))?;
        let mut res: std::collections::HashMap<String, Vec<Item>> = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        for list in res.values_mut() {
            for it in list.iter_mut() {
                it.id = scan::fresh_id();
            }
        }
        for list in res.values() {
            remember(list);
        }
        Ok(res)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// «Fiato corto» (docs/RISORSE.md): two samples `seconds` apart, statistics and rules.
#[tauri::command]
async fn breath_sample(app: AppHandle, seconds: f64) -> Result<breath::Breath, String> {
    CANCEL.store(false, Ordering::SeqCst);
    let rep = reporter(&app);
    tauri::async_runtime::spawn_blocking(move || breath::sample(seconds, &rep, breath::GHOST_AGE))
        .await
        .map_err(|e| e.to_string())?
}

/// Closes, stops or switches off what the last sample registered as `id` (never named by the page).
#[tauri::command]
async fn breath_act(id: u64, action: String) -> Result<breath::ActOut, String> {
    tauri::async_runtime::spawn_blocking(move || breath::act(id, &action))
        .await
        .map_err(|e| e.to_string())?
}

/// `--breath-json [seconds] [file] [--ghost-age seconds]`: «Fiato corto» without a window, for CI.
fn breath_main(args: &[String]) {
    let mut rest: Vec<&String> = vec![];
    let mut ghost = breath::GHOST_AGE;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--ghost-age" {
            ghost = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(ghost);
            i += 2;
            continue;
        }
        rest.push(&args[i]);
        i += 1;
    }
    let secs: f64 = rest.first().and_then(|v| v.parse().ok()).unwrap_or(20.0);
    let rep = Reporter::new(Arc::new(|_: String, _: Option<f64>| {}), &CANCEL);
    let json = match breath::sample(secs, &rep, ghost) {
        Ok(b) => serde_json::to_string_pretty(&b).unwrap_or_default(),
        Err(e) => serde_json::json!({ "error": e }).to_string(),
    };
    match rest.get(1) {
        Some(f) => { let _ = std::fs::write(f, json); }
        None => println!("{}", json),
    }
}

/// Schiaccia (docs/SCHIACCIA.md): the bytes of a file for the engine in the webview, as a raw response.
#[tauri::command]
async fn read_bytes(path: String) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || std::fs::read(&path).map(tauri::ipc::Response::new).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

/// Percent-decoding for the path/name headers (header values must be ASCII).
fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Schiaccia's result arrives as the raw request body; headers `x-path` (original) and `x-name` (result name).
/// The lighter file takes the original's place and the original goes to the Trash.
#[tauri::command]
async fn save_squeezed(request: tauri::ipc::Request<'_>) -> Result<String, String> {
    let header = |k: &str| request.headers().get(k).and_then(|v| v.to_str().ok()).map(pct_decode).unwrap_or_default();
    let (path, name) = (header("x-path"), header("x-name"));
    let tauri::ipc::InvokeBody::Raw(data) = request.body() else {
        return Err("expected raw bytes".into());
    };
    if path.is_empty() {
        return Err("missing path".into());
    }
    scan::replace_with_squeezed(Path::new(&path), &name, data).map(|p| p.to_string_lossy().to_string())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--elevated-scan") {
        elevated_main(args.get(i + 1).map(|s| s.as_str()).unwrap_or(""), args.get(i + 2).map(|s| s.as_str()).unwrap_or(""));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--breath-json") {
        breath_main(&args[i + 1..]);
        return;
    }
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            platform, disk_info, has_git, scan_category, cancel_scan, invalidate_index,
            trash_items, trash_size, empty_trash, existing, reveal, open_folder, open_url,
            app_version, install_update, install_kind, elevated_scan, read_bytes, save_squeezed,
            legal_accepted, legal_accept, quit_app, breath_sample, breath_act
        ])
        .run(tauri::generate_context!())
        .expect("error while running SuriClean");
}
