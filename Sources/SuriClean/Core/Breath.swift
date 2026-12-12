import Foundation
import Darwin
import AppKit

// «Fiato corto» (docs/RISORSE.md): who eats CPU or memory, measured on two time scales
// and compared with the other processes of the same Mac.
//
//   BreathRules    pure: processes in → groups with flags out (tested by --breath-self-test)
//   BreathSampler  libproc + ps + lsof + launchctl: two samples `window` seconds apart
//   BreathActions  close / force, only on processes of the last observation that pass `allowed`

// MARK: - Data

enum BreathFlag: String, CaseIterable, Hashable {
    case cpu, ghost, mem, grow, boot, system

    var label: String { t("mac.breath.flag.\(rawValue)") }
    var emoji: String {
        switch self {
        case .cpu: return "🔥"
        case .mem: return "🐘"
        case .grow: return "📈"
        case .ghost: return "👻"
        case .boot: return "🔁"
        case .system: return "🛡️"
        }
    }
    /// Severity, used to sort the list.
    var weight: Double {
        switch self {
        case .cpu: return 1000
        case .ghost: return 800
        case .mem: return 600
        case .grow: return 400
        case .boot: return 50
        case .system: return 0
        }
    }
}

/// One process at the end of the observation window (all the quantities of docs/RISORSE.md §1).
struct BreathProc: Hashable {
    var pid: Int32
    var ppid: Int32
    var uid: UInt32
    /// Start time (seconds since 1970): with the pid it identifies the process (pids are reused).
    var startSec: Int64
    var name: String
    var path: String
    /// E: seconds since it started.
    var elapsed: Double
    /// T: CPU seconds used since it started (user + system).
    var cpuTime: Double
    /// W: CPU in the window, % of one core.
    var cpuNow: Double
    /// M: real memory (phys_footprint, or RSS when only `ps` can see it), bytes.
    var memory: Int64
    /// G: M(end) − M(start), bytes.
    var growth: Int64
    /// Seen in both samples (W covers the whole window).
    var fullWindow: Bool = true
    var ports: [Int] = []
    var hasWindow = false
    var parentAlive = true
    /// Label of the third-party launchd job that started it.
    var launchLabel: String?

    /// L: average CPU of its life, % of one core.
    var cpuLife: Double { elapsed > 0 ? cpuTime / elapsed * 100 : 0 }
}

struct BreathGroup: Identifiable {
    /// Stable key: "u|…" for the user's groups, "s|uid|…" for system ones.
    let id: String
    var name: String
    var appPath: String?
    var procs: [BreathProc]
    var isSystem: Bool
    var uid: UInt32
    var elapsed: Double = 0
    var cpuTime: Double = 0
    var cpuNow: Double = 0
    var memory: Int64 = 0
    var growth: Int64 = 0
    var zNow: Double = 0
    var zLife: Double = 0
    var zMem: Double = 0
    var flags: Set<BreathFlag> = []
    var ghostPIDs: Set<Int32> = []
    var launchLabels: [String] = []

    var cpuLife: Double { elapsed > 0 ? cpuTime / elapsed * 100 : 0 }
    // «at startup» alone is not being short of breath: those are listed under «All'avvio»
    var isFlagged: Bool { !flags.subtracting([.system, .boot]).isEmpty }
    var score: Double { flags.reduce(0) { $0 + $1.weight } + min(cpuNow, 400) + Double(memory) / 1_073_741_824 }
    var sortedFlags: [BreathFlag] { BreathFlag.allCases.filter { flags.contains($0) } }
}

// MARK: - Rules (pure)

enum BreathRules {
    // §4 thresholds
    static let burnNow = 60.0, burnLife = 20.0, burnMinAge = 120.0
    static let slowLife = 50.0, slowMinAge = 600.0
    static let zLimit = 3.5, zMinNow = 30.0
    static let memRAM = 0.10, memZRAM = 0.05
    static let growFrac = 0.05, growMin: Int64 = 50 * 1_048_576
    static let ghostAge = 12.0 * 3600
    // §3 MAD floors: 0.5 % for CPU, 0.05 for log10(memory)
    static let madCPU = 0.5, madMem = 0.05

    static let devNames: Set<String> = [
        "node", "nodejs", "npm", "npx", "pnpm", "yarn", "tsx", "ts-node",
        "python", "ruby", "irb", "rails", "puma", "java", "deno", "bun", "php", "php-fpm",
        "go", "gopls", "dotnet", "docker", "docker-proxy", "com.docker.backend", "perl", "uvicorn", "gunicorn"
    ]

    static func isDev(name: String, path: String) -> Bool {
        let n = name.lowercased()
        if devNames.contains(n) { return true }
        if n.hasPrefix("python") || n.hasPrefix("ruby") || n.hasPrefix("php") || n.hasPrefix("node") { return true }
        return path.contains("/go-build")
    }

    static let systemPrefixes = ["/System/", "/usr/libexec/", "/usr/sbin/", "/sbin/", "/Library/Apple/"]

    /// 🛡️: the system's own, or another user's. Never touched.
    static func isSystem(_ p: BreathProc, myUID: UInt32) -> Bool {
        if p.pid <= 1 || p.uid != myUID { return true }
        if p.name == "kernel_task" || p.name == "launchd" { return true }
        return systemPrefixes.contains { p.path.hasPrefix($0) }
    }

    /// The outermost .app of a path: VS Code's «Code Helper (Renderer).app» counts as VS Code.
    static func appBundle(_ path: String) -> String? {
        guard path.hasPrefix("/") else { return nil }
        var acc = ""
        for c in path.split(separator: "/") {
            acc += "/" + c
            if c.hasSuffix(".app") { return acc }
        }
        return nil
    }

    static func median(_ v: [Double]) -> Double {
        guard !v.isEmpty else { return 0 }
        let s = v.sorted()
        let m = s.count / 2
        return s.count % 2 == 1 ? s[m] : (s[m - 1] + s[m]) / 2
    }

    static func mad(_ v: [Double]) -> Double {
        let m = median(v)
        return median(v.map { abs($0 - m) })
    }

    /// Robust z (Iglewicz and Hoaglin): (x − median) / (1.4826 · MAD), MAD never below `floor`.
    static func z(_ x: Double, median m: Double, mad: Double, floor: Double) -> Double {
        (x - m) / (1.4826 * max(mad, floor))
    }

    static func logMem(_ m: Int64) -> Double { log10(Double(max(m, 1))) }

    /// Groups the processes by app, measures them against the user's other groups and sets the flags.
    /// `names`: display name of an .app path (filled by the UI, empty in tests).
    static func evaluate(_ procs: [BreathProc], ram: Int64, myUID: UInt32, selfPID: Int32,
                         window: Double, names: [String: String] = [:]) -> [BreathGroup] {
        var groups: [String: BreathGroup] = [:]
        var order: [String] = []
        for p in procs where p.pid != selfPID {
            let sys = isSystem(p, myUID: myUID)
            let app = appBundle(p.path)
            let base = app ?? p.name
            let key = sys ? "s|\(p.uid)|\(base)" : "u|\(base)"
            if groups[key] == nil {
                let display = app.map { names[$0] ?? (($0 as NSString).lastPathComponent as NSString).deletingPathExtension } ?? p.name
                groups[key] = BreathGroup(id: key, name: display, appPath: app, procs: [], isSystem: sys, uid: p.uid)
                order.append(key)
            }
            groups[key]!.procs.append(p)
        }
        var list: [BreathGroup] = order.compactMap { groups[$0] }
        for i in list.indices {
            let ps = list[i].procs
            list[i].elapsed = ps.map { $0.elapsed }.max() ?? 0
            list[i].cpuTime = ps.reduce(0) { $0 + $1.cpuTime }
            list[i].cpuNow = ps.reduce(0) { $0 + $1.cpuNow }
            list[i].memory = ps.reduce(Int64(0)) { $0 + $1.memory }
            list[i].growth = ps.reduce(Int64(0)) { $0 + $1.growth }
            list[i].launchLabels = Array(Set(ps.compactMap { $0.launchLabel })).sorted()
            list[i].procs.sort { $0.cpuNow != $1.cpuNow ? $0.cpuNow > $1.cpuNow : $0.memory > $1.memory }
        }
        // §3: statistics only on the user's groups
        let mine = list.filter { !$0.isSystem }
        let nowV = mine.map { $0.cpuNow }, lifeV = mine.map { $0.cpuLife }, memV = mine.map { logMem($0.memory) }
        let mNow = median(nowV), dNow = mad(nowV)
        let mLife = median(lifeV), dLife = mad(lifeV)
        let mMem = median(memV), dMem = mad(memV)
        let ramD = Double(max(ram, 1))
        for i in list.indices {
            var g = list[i]
            let W = g.cpuNow, L = g.cpuLife, E = g.elapsed, M = Double(g.memory)
            if !g.isSystem {
                g.zNow = z(W, median: mNow, mad: dNow, floor: madCPU)
                g.zLife = z(L, median: mLife, mad: dLife, floor: madCPU)
                g.zMem = z(logMem(g.memory), median: mMem, mad: dMem, floor: madMem)
            }
            // a process seen in one sample only has no full-window W: the z rule waits for the next look
            let observedWhole = g.procs.contains { $0.fullWindow }
            let burns = (W >= burnNow && L >= burnLife && E >= burnMinAge)
                || (L >= slowLife && E >= slowMinAge)
                || (!g.isSystem && observedWhole && g.zNow >= zLimit && g.zLife >= zLimit && W >= zMinNow)
            if burns { g.flags.insert(.cpu) }
            if M >= memRAM * ramD || (!g.isSystem && g.zMem >= zLimit && M >= memZRAM * ramD) { g.flags.insert(.mem) }
            if g.growth >= growMin && Double(g.growth) >= growFrac * M { g.flags.insert(.grow) }
            if g.isSystem {
                g.flags.insert(.system)
            } else {
                for p in g.procs where isDev(name: p.name, path: p.path) && p.elapsed >= ghostAge && !p.hasWindow
                    && (!p.parentAlive || !p.ports.isEmpty) {
                    g.ghostPIDs.insert(p.pid)
                }
                if !g.ghostPIDs.isEmpty { g.flags.insert(.ghost) }
                if !g.launchLabels.isEmpty { g.flags.insert(.boot) }
            }
            list[i] = g
        }
        return list.sorted { $0.score > $1.score }
    }
}

// MARK: - Sampling (libproc, ps, lsof, launchctl)

struct BreathRaw {
    var pid: Int32
    var ppid: Int32
    var uid: UInt32
    var startSec: Int64
    var start: Date?
    var name: String
    var path: String
    var cpu: Double       // seconds
    var mem: Int64
}

struct BreathObservation {
    var date: Date
    var window: Double
    var procs: [BreathProc]
    var launch: [LaunchItem]
}

enum BreathSampler {
    /// Observation window, seconds (20, like systemd-oomd; `defaults write com.suriclean.app suri.breath.window 10`).
    static var windowSeconds: Double {
        let v = UserDefaults.standard.double(forKey: "suri.breath.window")
        return v >= 3 && v <= 120 ? v : 20
    }

    private static let timebase: (Double, Double) = {
        var i = mach_timebase_info_data_t()
        mach_timebase_info(&i)
        return (Double(max(i.numer, 1)), Double(max(i.denom, 1)))
    }()

    /// rusage times are mach absolute time units (nanoseconds on Intel, ticks on Apple silicon).
    static func seconds(_ ticks: UInt64) -> Double { Double(ticks) * timebase.0 / timebase.1 / 1e9 }

    private static func cString<T>(_ tuple: T) -> String {
        var copy = tuple
        return withUnsafeBytes(of: &copy) { raw in String(decoding: raw.prefix(while: { $0 != 0 }), as: UTF8.self) }
    }

    static func allPIDs() -> [Int32] {
        let n = proc_listallpids(nil, 0)
        guard n > 0 else { return [] }
        var pids = [Int32](repeating: 0, count: Int(n) + 64)
        let got = pids.withUnsafeMutableBufferPointer { buf -> Int32 in
            proc_listallpids(UnsafeMutableRawPointer(buf.baseAddress), Int32(buf.count * MemoryLayout<Int32>.size))
        }
        guard got > 0 else { return [] }
        return Array(pids.prefix(Int(got)))
    }

    static func bsdInfo(_ pid: Int32) -> proc_bsdinfo? {
        var info = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.size)
        let r = proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size)
        return r == size ? info : nil
    }

    static func path(_ pid: Int32) -> String {
        var buf = [CChar](repeating: 0, count: 4096)   // PROC_PIDPATHINFO_MAXSIZE
        let n = proc_pidpath(pid, &buf, UInt32(buf.count))
        return n > 0 ? String(cString: buf) : ""
    }

    /// (uid, start) of a live process, to make sure a pid still is the process we measured.
    static func identity(_ pid: Int32) -> (uid: UInt32, startSec: Int64)? {
        guard let i = bsdInfo(pid) else { return nil }
        return (i.pbi_uid, Int64(i.pbi_start_tvsec))
    }

    /// ps sees every process (CPU time, RSS, age), also those of root and other users.
    static func psTable() -> [Int32: BreathRaw] {
        let r = Shell.run("/bin/ps", ["-axo", "pid=,ppid=,uid=,time=,etime=,rss=,comm="])
        var out: [Int32: BreathRaw] = [:]
        let now = Date()
        for line in r.output.split(separator: "\n") {
            var fields: [String] = []
            var rest = Substring(line)
            for _ in 0..<6 {
                rest = rest.drop(while: { $0 == " " || $0 == "\t" })
                guard let end = rest.firstIndex(where: { $0 == " " || $0 == "\t" }) else { break }
                fields.append(String(rest[..<end]))
                rest = rest[end...]
            }
            let comm = rest.trimmingCharacters(in: .whitespaces)
            guard fields.count == 6, !comm.isEmpty, let pid = Int32(fields[0]), let ppid = Int32(fields[1]),
                  let uid = UInt32(fields[2]) else { continue }
            let cpu = parseClock(fields[3]) ?? 0
            let age = parseClock(fields[4]) ?? 0
            let start = now.addingTimeInterval(-age)
            out[pid] = BreathRaw(pid: pid, ppid: ppid, uid: uid, startSec: Int64(start.timeIntervalSince1970), start: start,
                                 name: (comm as NSString).lastPathComponent, path: comm.hasPrefix("/") ? comm : "",
                                 cpu: cpu, mem: (Int64(fields[5]) ?? 0) * 1024)
        }
        return out
    }

    /// "[[dd-]hh:]mm:ss[.cc]" → seconds (ps `time` and `etime`).
    static func parseClock(_ s: String) -> Double? {
        var days = 0.0
        var clock = Substring(s)
        if let dash = clock.firstIndex(of: "-") {
            days = Double(clock[..<dash]) ?? 0
            clock = clock[clock.index(after: dash)...]
        }
        var total = 0.0
        for part in clock.split(separator: ":") {
            guard let v = Double(part) else { return nil }
            total = total * 60 + v
        }
        return days * 86400 + total
    }

    /// One sample of every process: libproc where allowed (own processes), ps for the rest.
    static func snapshot() -> [Int32: BreathRaw] {
        var out = psTable()
        for pid in allPIDs() where pid > 0 {
            guard let info = bsdInfo(pid) else { continue }
            var ru = rusage_info_v2()
            let ok = withUnsafeMutablePointer(to: &ru) { p -> Int32 in
                p.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V2, $0) }
            }
            var name = cString(info.pbi_name)
            if name.isEmpty { name = cString(info.pbi_comm) }
            let startSec = Int64(info.pbi_start_tvsec)
            let start = Date(timeIntervalSince1970: Double(info.pbi_start_tvsec) + Double(info.pbi_start_tvusec) / 1e6)
            var p = path(pid)
            if p.isEmpty { p = out[pid]?.path ?? "" }
            if ok == 0 {
                out[pid] = BreathRaw(pid: pid, ppid: Int32(info.pbi_ppid), uid: info.pbi_uid, startSec: startSec, start: start,
                                     name: name, path: p,
                                     cpu: seconds(ru.ri_user_time) + seconds(ru.ri_system_time),
                                     mem: Int64(ru.ri_phys_footprint))
            } else if var old = out[pid] {
                old.ppid = Int32(info.pbi_ppid); old.uid = info.pbi_uid
                old.startSec = startSec; old.start = start
                if !name.isEmpty { old.name = name }
                if !p.isEmpty { old.path = p }
                out[pid] = old
            }
        }
        return out
    }

    /// Ports the user's processes listen on (lsof only shows our own without root).
    static func listening() -> [Int32: [Int]] {
        let r = Shell.run("/usr/sbin/lsof", ["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"])
        var out: [Int32: Set<Int>] = [:]
        var pid: Int32 = 0
        for line in r.output.split(separator: "\n") {
            guard let f = line.first else { continue }
            let v = line.dropFirst()
            if f == "p" {
                pid = Int32(v) ?? 0
            } else if f == "n", pid > 0, let c = v.lastIndex(of: ":"), let port = Int(v[v.index(after: c)...]) {
                out[pid, default: []].insert(port)
            }
        }
        return out.mapValues { $0.sorted() }
    }

    /// Two samples `window` seconds apart. `stop` is checked every half second.
    static func observe(window: Double, stop: (() -> Bool)? = nil) -> BreathObservation {
        let t0 = Date()
        let a = snapshot()
        while Date().timeIntervalSince(t0) < window {
            if stop?() == true { break }
            Thread.sleep(forTimeInterval: 0.5)
        }
        let b = snapshot()
        let t1 = Date()
        let dt = max(t1.timeIntervalSince(t0), 0.5)
        let ports = listening()
        let launch = LaunchItems.scan()
        let known = Set(launch.items.map { $0.label })
        var byProgram: [String: String] = [:]
        for it in launch.items { if let p = it.program { byProgram[p] = it.label } }
        var procs: [BreathProc] = []
        for (pid, r) in b {
            let e = max(r.start.map { t1.timeIntervalSince($0) } ?? 0, 0)
            var w = 0.0, g: Int64 = 0, whole = false
            // same process in both samples (ps-only start times can move by a second)
            if let old = a[pid], abs(old.startSec - r.startSec) <= 2 {
                w = max(r.cpu - old.cpu, 0) / dt * 100
                g = r.mem - old.mem
                whole = true
            } else {
                // born during the window: all its CPU time fell inside it
                w = r.cpu / dt * 100
            }
            var label: String?
            if let l = launch.pidLabels[pid], known.contains(l) { label = l } else if let l = byProgram[r.path] { label = l }
            procs.append(BreathProc(pid: pid, ppid: r.ppid, uid: r.uid, startSec: r.startSec, name: r.name, path: r.path,
                                    elapsed: e, cpuTime: r.cpu, cpuNow: w, memory: r.mem, growth: g, fullWindow: whole,
                                    ports: ports[pid] ?? [], hasWindow: false,
                                    parentAlive: r.ppid > 1 && b[r.ppid] != nil, launchLabel: label))
        }
        return BreathObservation(date: t1, window: dt, procs: procs, launch: launch.items)
    }

    // MARK: memory pressure (§5)

    /// 1 normal, 2 warning, 4 critical; 0 unknown.
    static func pressureLevel() -> Int {
        var v: Int32 = 0
        var size = MemoryLayout<Int32>.size
        return sysctlbyname("kern.memorystatus_vm_pressure_level", &v, &size, nil, 0) == 0 ? Int(v) : 0
    }

    static func swap() -> (used: Int64, total: Int64) {
        var x = xsw_usage()
        var size = MemoryLayout<xsw_usage>.size
        guard sysctlbyname("vm.swapusage", &x, &size, nil, 0) == 0 else { return (0, 0) }
        return (Int64(x.xsu_used), Int64(x.xsu_total))
    }
}

// MARK: - Actions on processes (only from the registry of the last observation)

enum BreathActions {
    static var myUID: UInt32 { getuid() }

    /// Never pid ≤ 1, SuriClean itself, another user's or a system process, or a pid that is now someone else.
    static func allowed(_ p: BreathProc, in group: BreathGroup) -> Bool {
        guard !group.isSystem, p.pid > 1, p.pid != getpid(), p.uid == myUID,
              !BreathRules.isSystem(p, myUID: myUID) else { return false }
        guard let now = BreathSampler.identity(p.pid) else { return false }
        return now.uid == myUID && now.startSec == p.startSec
    }

    static func isAlive(_ p: BreathProc) -> Bool {
        guard let now = BreathSampler.identity(p.pid) else { return false }
        return now.startSec == p.startSec
    }

    /// «Chiudi»: apps are asked to quit (they can ask to save), other processes get SIGTERM.
    @MainActor
    static func close(_ procs: [BreathProc]) -> Int {
        let apps = procs.compactMap { NSRunningApplication(processIdentifier: $0.pid) }.filter { $0.activationPolicy == .regular }
        if !apps.isEmpty {
            // the helpers follow their app
            return apps.reduce(0) { $0 + ($1.terminate() ? 1 : 0) }
        }
        var n = 0
        for p in procs {
            if let app = NSRunningApplication(processIdentifier: p.pid), app.bundleURL != nil, app.activationPolicy != .prohibited {
                if app.terminate() { n += 1 }
            } else if kill(p.pid, SIGTERM) == 0 { n += 1 }
        }
        return n
    }

    /// «Forza chiusura»: no questions, unsaved data is lost (the UI warns first).
    @MainActor
    static func force(_ procs: [BreathProc]) -> Int {
        var n = 0
        for p in procs {
            if let app = NSRunningApplication(processIdentifier: p.pid), app.bundleURL != nil, app.forceTerminate() {
                n += 1
            } else if kill(p.pid, SIGKILL) == 0 { n += 1 }
        }
        return n
    }
}

// MARK: - Self-test without UI:  SuriClean --breath-self-test   (and --breath-live [seconds])

enum BreathSelfTest {
    static func runIfRequested() {
        let a = CommandLine.arguments
        // `--self-test` is the name docs/RISORSE.md uses
        if a.contains("--breath-self-test") || a.contains("--self-test") { exit(run() ? 0 : 1) }
        if let i = a.firstIndex(of: "--breath-live") {
            let secs = i + 1 < a.count ? Double(a[i + 1]) ?? 5 : 5
            live(window: secs)
            exit(0)
        }
    }

    private static func fake(_ pid: Int32, _ name: String, path: String? = nil, uid: UInt32 = 501, ppid: Int32 = 100,
                             age: Double, life: Double, now: Double, mem: Int64, growth: Int64 = 0,
                             ports: [Int] = [], window: Bool = false, parentAlive: Bool = true, whole: Bool = true) -> BreathProc {
        BreathProc(pid: pid, ppid: ppid, uid: uid, startSec: 1_700_000_000 + Int64(pid), name: name,
                   path: path ?? "/usr/local/bin/\(name)", elapsed: age, cpuTime: life / 100 * age, cpuNow: now,
                   memory: mem, growth: growth, fullWindow: whole, ports: ports, hasWindow: window, parentAlive: parentAlive)
    }

    /// Fake processes on a 2015 MacBook with 8 GB: checks every rule of docs/RISORSE.md §4.
    static func run() -> Bool {
        let MB: Int64 = 1_048_576, GB: Int64 = 1_073_741_824
        let ram = 8 * GB
        var fails = 0
        func check(_ ok: Bool, _ what: String) {
            print((ok ? "OK   " : "FAIL ") + what)
            if !ok { fails += 1 }
        }

        // statistics
        check(BreathRules.median([1, 2, 3, 4, 100]) == 3, "median of 1,2,3,4,100 is 3")
        check(BreathRules.median([1, 2, 3, 4]) == 2.5, "median of 1,2,3,4 is 2.5")
        check(BreathRules.mad([1, 2, 3, 4, 100]) == 1, "MAD of 1,2,3,4,100 is 1 (one crazy value does not move it)")
        check(abs(BreathRules.z(10, median: 1, mad: 0, floor: 0.5) - 9 / (1.4826 * 0.5)) < 1e-9, "z uses the MAD floor")
        check(BreathRules.appBundle("/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper (Renderer).app/Contents/MacOS/Code Helper (Renderer)")
              == "/Applications/Visual Studio Code.app", "a helper belongs to its outer app")
        check(BreathSampler.parseClock("1-02:03:04") == 93784, "ps clock with days")
        check(BreathSampler.parseClock("125:03.50") == 7503.5, "ps CPU time in minutes")

        // a quiet Mac: ordinary apps
        var procs: [BreathProc] = [
            fake(201, "Finder", path: "/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder", age: 86400, life: 0.3, now: 0.5, mem: 120 * MB, window: true),
            fake(202, "Safari", path: "/Applications/Safari.app/Contents/MacOS/Safari", age: 7200, life: 1.5, now: 2, mem: 300 * MB, window: true),
            fake(203, "Notes", path: "/Applications/Notes.app/Contents/MacOS/Notes", age: 3600, life: 0.4, now: 0.2, mem: 90 * MB, window: true),
            fake(204, "Mail", path: "/Applications/Mail.app/Contents/MacOS/Mail", age: 50000, life: 0.8, now: 1, mem: 200 * MB, window: true),
            fake(205, "Terminal", path: "/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal", age: 9000, life: 0.6, now: 0.4, mem: 70 * MB, window: true),
            fake(206, "zsh", path: "/bin/zsh", age: 9000, life: 0.1, now: 0, mem: 4 * MB),
            fake(207, "Music", path: "/System/Applications/Music.app/Contents/MacOS/Music", age: 4000, life: 2, now: 1.5, mem: 150 * MB, window: true),
            fake(208, "Preview", path: "/Applications/Preview.app/Contents/MacOS/Preview", age: 1200, life: 0.5, now: 0.1, mem: 60 * MB, window: true),
            fake(209, "Slack", path: "/Applications/Slack.app/Contents/MacOS/Slack", age: 30000, life: 3, now: 2.5, mem: 350 * MB, window: true),
            fake(210, "Slack Helper", path: "/Applications/Slack.app/Contents/Frameworks/Slack Helper.app/Contents/MacOS/Slack Helper", age: 29000, life: 1, now: 1, mem: 150 * MB),
            fake(211, "ssh-agent", path: "/usr/bin/ssh-agent", age: 90000, life: 0, now: 0, mem: 2 * MB),
            fake(212, "Calendar", path: "/Applications/Calendar.app/Contents/MacOS/Calendar", age: 5000, life: 0.2, now: 0.3, mem: 80 * MB, window: true),
            fake(213, "node", path: "/usr/local/bin/node", ppid: 205, age: 13 * 3600, life: 0.5, now: 0.2, mem: 80 * MB, parentAlive: true),
        ]
        // 1. burns CPU: `yes > /dev/null` for an hour
        procs.append(fake(301, "yes", path: "/usr/bin/yes", age: 3600, life: 95, now: 99, mem: 1 * MB))
        // 2. just opened, short spike: high W, low L
        procs.append(fake(302, "Pages", path: "/Applications/Pages.app/Contents/MacOS/Pages", age: 150, life: 2.5, now: 85, mem: 180 * MB, window: true))
        // 2b. born during the window (one sample only): its W counts, the z rule waits
        procs.append(fake(303, "Keynote", path: "/Applications/Keynote.app/Contents/MacOS/Keynote", age: 12, life: 45, now: 45, mem: 150 * MB, window: true, whole: false))
        // 3. old and always busy: L high for days, W low right now
        procs.append(fake(304, "photosync", path: "/Users/me/bin/photosync", age: 3 * 86400, life: 55, now: 12, mem: 100 * MB))
        // 4. memory: 3 GB on 8 GB; and 350 MB, which is under 5 % of the RAM
        procs.append(fake(305, "Chrome", path: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", age: 20000, life: 4, now: 3, mem: 3 * GB, window: true))
        procs.append(fake(306, "Electron", path: "/Applications/Bloat.app/Contents/MacOS/Electron", age: 20000, life: 0.5, now: 0.5, mem: 350 * MB, window: true))
        // 5. growing: +200 MB in the window
        procs.append(fake(307, "leaky", path: "/Users/me/bin/leaky", age: 5000, life: 1, now: 1, mem: 900 * MB, growth: 200 * MB))
        // 6. forgotten dev server: node for 13 h, orphan, listening on 3000
        procs.append(fake(308, "node", path: "/Users/me/.nvm/versions/node/v20/bin/node", ppid: 1, age: 13 * 3600, life: 0.2, now: 0.1, mem: 90 * MB, ports: [3000], parentAlive: false))
        // 6b. python listening, parent alive, only 2 h: not forgotten
        procs.append(fake(309, "python3.12", path: "/opt/homebrew/bin/python3.12", age: 7200, life: 0.1, now: 0, mem: 30 * MB, ports: [8000]))
        // 7. autostart agent
        var agent = fake(310, "updater", path: "/Users/me/Library/Application Support/X/updater", age: 90000, life: 0.1, now: 0, mem: 20 * MB)
        agent.launchLabel = "com.example.updater"
        procs.append(agent)
        // 8. system and other users: never in the statistics, never actionable
        procs.append(fake(0, "kernel_task", path: "", uid: 0, ppid: 0, age: 90000, life: 30, now: 80, mem: 1 * GB))
        procs.append(fake(401, "mds_stores", path: "/System/Library/Frameworks/CoreServices.framework/Frameworks/Metadata.framework/Versions/A/Support/mds_stores", uid: 0, ppid: 1, age: 3000, life: 60, now: 90, mem: 200 * MB))
        procs.append(fake(402, "node", path: "/usr/local/bin/node", uid: 502, ppid: 1, age: 50 * 3600, life: 0.1, now: 0, mem: 50 * MB, ports: [4000], parentAlive: false))
        // 9. SuriClean itself is never listed
        procs.append(fake(999, "SuriClean", path: "/Applications/SuriClean.app/Contents/MacOS/SuriClean", age: 60, life: 90, now: 90, mem: 3 * GB))

        let groups = BreathRules.evaluate(procs, ram: ram, myUID: 501, selfPID: 999, window: 20)
        func g(_ name: String, system: Bool = false) -> BreathGroup? { groups.first { $0.name == name && $0.isSystem == system } }
        func has(_ name: String, _ f: BreathFlag, system: Bool = false) -> Bool { g(name, system: system)?.flags.contains(f) ?? false }

        check(has("yes", .cpu), "🔥 yes (W 99 %, L 95 %, 1 h)")
        check(!has("Pages", .cpu), "no 🔥 for a short spike of an app opened 2.5 min ago (L 2.5 %)")
        check(!has("Keynote", .cpu), "no 🔥 for an app born during the window")
        check(has("photosync", .cpu), "🔥 photosync (L 55 % for 3 days)")
        check(!has("Safari", .cpu) && !has("Slack", .cpu), "no 🔥 for quiet apps")
        check(has("Google Chrome", .mem), "🐘 Chrome (3 GB = 37 % of the RAM)")
        check(!has("Bloat", .mem), "no 🐘 under 5 % of the RAM, even when z is high")
        check(!has("Safari", .mem), "no 🐘 for Safari (300 MB)")
        check(has("leaky", .grow), "📈 leaky (+200 MB on 900 MB)")
        check(!has("Google Chrome", .grow), "no 📈 without growth")
        let nodeG = g("node")
        check(nodeG?.flags.contains(.ghost) == true, "👻 node orphan for 13 h, listening on 3000")
        check(nodeG?.ghostPIDs == Set<Int32>([308]), "👻 only the orphan node, not the one with a live parent")
        check(!has("python3.12", .ghost), "no 👻 for a 2 h python server")
        check(has("updater", .boot), "🔁 the launchd agent")
        check(g("Slack")?.procs.count == 2, "Slack and Slack Helper are one row")
        check(has("kernel_task", .system, system: true) && has("mds_stores", .system, system: true), "🛡️ kernel_task and Spotlight")
        check(has("node", .system, system: true) && !has("node", .ghost, system: true), "🛡️ another user's node, never 👻")
        check(has("Finder", .system, system: true) && has("Music", .system, system: true), "🛡️ apps in /System")
        check(!groups.contains { $0.procs.contains { $0.pid == 999 } }, "SuriClean itself is not listed")
        let worst = groups.first { !$0.isSystem }
        check(worst?.name == "yes", "the worst one is first (got \(worst?.name ?? "-"))")

        // the z rule alone: on a quiet machine 35 % now and for its whole 90 s life is anomalous
        var quiet = procs.filter { $0.pid < 300 }
        quiet.append(fake(320, "render", path: "/Users/me/bin/render", age: 90, life: 35, now: 35, mem: 50 * MB))
        let q = BreathRules.evaluate(quiet, ram: ram, myUID: 501, selfPID: 999, window: 20)
        check(q.first { $0.name == "render" }?.flags.contains(.cpu) == true, "🔥 by robust z (W 35 %, L 35 %, z ≥ 3.5)")

        // the z rule on memory: on a Mac of small apps, 600 MB (7 % of the RAM) stands out
        var small: [BreathProc] = (0..<9).map { i in
            fake(500 + Int32(i), "tool\(i)", path: "/Users/me/bin/tool\(i)", age: 5000, life: 0.5, now: 0.5, mem: (60 + Int64(i) * 5) * MB)
        }
        small.append(fake(520, "fatty", path: "/Users/me/bin/fatty", age: 5000, life: 0.5, now: 0.5, mem: 600 * MB))
        let s = BreathRules.evaluate(small, ram: ram, myUID: 501, selfPID: 999, window: 20)
        check(s.first { $0.name == "fatty" }?.flags.contains(.mem) == true, "🐘 by robust z (600 MB among 60–100 MB apps)")
        check(s.first { $0.name == "tool8" }?.flags.contains(.mem) == false, "no 🐘 for an ordinary 100 MB tool")

        print(fails == 0 ? "breath self-test: all OK" : "breath self-test: \(fails) FAIL")
        fflush(stdout)
        return fails == 0
    }

    /// A real observation, printed: CI checks that `yes` is 🔥 and that the python server listens.
    static func live(window: Double) {
        let o = BreathSampler.observe(window: window)
        var procs = o.procs
        let regular = Set(NSWorkspace.shared.runningApplications.filter { $0.activationPolicy == .regular }.map { $0.processIdentifier })
        for i in procs.indices { procs[i].hasWindow = regular.contains(procs[i].pid) }
        let groups = BreathRules.evaluate(procs, ram: Int64(ProcessInfo.processInfo.physicalMemory), myUID: getuid(),
                                          selfPID: getpid(), window: o.window)
        print("pressure \(BreathSampler.pressureLevel()) swap \(BreathSampler.swap().used) window \(String(format: "%.1f", o.window)) s, \(o.procs.count) processes, \(o.launch.count) launch items")
        for g in groups.prefix(40) {
            let flags = g.sortedFlags.map { $0.rawValue }.joined(separator: ",")
            let ports = Array(Set(g.procs.flatMap { $0.ports })).sorted().map(String.init).joined(separator: ",")
            print(String(format: "%@\t[%@]\tW %.1f\tL %.1f\tE %.0f s\tM %lld MB\tG %lld MB\tz %.1f/%.1f/%.1f\tports %@",
                         g.name, flags, g.cpuNow, g.cpuLife, g.elapsed, g.memory / 1_048_576, g.growth / 1_048_576,
                         g.zNow, g.zLife, g.zMem, ports))
        }
        fflush(stdout)
    }
}
