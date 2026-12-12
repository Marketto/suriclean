import SwiftUI
import AppKit

/// What the last observation of «Fiato corto» found (docs/RISORSE.md). It is also the registry:
/// actions only reach processes and launch items listed here, after `BreathActions.allowed`.
struct BreathReport {
    var date: Date
    var window: Double
    /// Every process of the observation (kept to evaluate again after a close).
    var procs: [BreathProc]
    var groups: [BreathGroup]
    var launch: [LaunchItem]
    var pressure: Int
    var swapUsed: Int64
    var swapTotal: Int64
    var ram: Int64
    var names: [String: String]

    var flagged: [BreathGroup] { groups.filter { !$0.isSystem && $0.isFlagged } }
    var others: [BreathGroup] { groups.filter { !$0.isSystem && !$0.isFlagged }.sorted { $0.cpuNow != $1.cpuNow ? $0.cpuNow > $1.cpuNow : $0.memory > $1.memory } }
    var system: [BreathGroup] { groups.filter { $0.isSystem } }

    func group(_ id: String) -> BreathGroup? { groups.first { $0.id == id } }
    func items(for g: BreathGroup) -> [LaunchItem] { launch.filter { g.launchLabels.contains($0.label) } }
}

enum BreathAction {
    /// pid nil = every process of the group.
    case close(group: String, pid: Int32?)
    case force(group: String, pid: Int32?)
    case launch(item: String, LaunchItems.Action)
}

extension AppModel {
    var breathObserving: Bool { breathSince != nil }

    /// Two samples `window` seconds apart; the UI stays free meanwhile (no busy overlay).
    func observeBreath() {
        guard !needsConsent, breathSince == nil else { return }
        let window = BreathSampler.windowSeconds
        breathSince = Date()
        breathWindow = window
        Chiptune.shared.sfx(.whoosh)
        Task {
            let o = await Task.detached(priority: .utility) { BreathSampler.observe(window: window) }.value
            let (pressure, swap) = await Task.detached(priority: .utility) { (BreathSampler.pressureLevel(), BreathSampler.swap()) }.value
            var names: [String: String] = [:]
            var regular = Set<Int32>()
            for app in NSWorkspace.shared.runningApplications {
                if app.activationPolicy == .regular { regular.insert(app.processIdentifier) }
                if let u = app.bundleURL, let n = app.localizedName { names[u.standardizedFileURL.path] = n }
            }
            var procs = o.procs
            for i in procs.indices { procs[i].hasWindow = regular.contains(procs[i].pid) }
            let ram = Int64(ProcessInfo.processInfo.physicalMemory)
            let groups = BreathRules.evaluate(procs, ram: ram, myUID: getuid(), selfPID: getpid(), window: o.window, names: names)
            breath = BreathReport(date: o.date, window: o.window, procs: procs, groups: groups, launch: o.launch,
                                  pressure: pressure, swapUsed: swap.used, swapTotal: swap.total, ram: ram, names: names)
            breathTried = []
            breathSince = nil
            Chiptune.shared.sfx(.coin)
        }
    }

    /// Groups the processes again, without those of `acted` that are gone (after a close).
    private func reevaluateBreath(_ acted: [BreathProc] = []) {
        guard var r = breath else { return }
        let gone = Set(acted.filter { !BreathActions.isAlive($0) }.map { $0.pid })
        r.procs = r.procs.filter { !gone.contains($0.pid) }
        r.groups = BreathRules.evaluate(r.procs, ram: r.ram, myUID: getuid(), selfPID: getpid(), window: r.window, names: r.names)
        breath = r
    }

    func breathPerform(_ action: BreathAction) {
        guard let r = breath else { return }
        switch action {
        case .close(let gid, let pid), .force(let gid, let pid):
            let forced: Bool
            if case .force = action { forced = true } else { forced = false }
            guard let g = r.group(gid) else { showToast(t("mac.breath.toast.stale")); return }
            let chosen = g.procs.filter { pid == nil || $0.pid == pid }
            let ok = chosen.filter { BreathActions.allowed($0, in: g) }
            guard !ok.isEmpty else {
                showToast(g.isSystem ? t("mac.breath.toast.refused") : t("mac.breath.toast.stale"))
                Chiptune.shared.sfx(.error)
                return
            }
            let name = pid.flatMap { p in chosen.first { $0.pid == p }?.name } ?? g.name
            _ = forced ? BreathActions.force(ok) : BreathActions.close(ok)
            breathTried.insert(gid)
            Chiptune.shared.sfx(forced ? .whoosh : .pop)
            Task {
                try? await Task.sleep(nanoseconds: 2_000_000_000)
                let alive = ok.filter { BreathActions.isAlive($0) }
                reevaluateBreath(ok)
                if alive.isEmpty {
                    showToast(forced ? t("mac.breath.toast.forced", name) : t("mac.breath.toast.closed", name))
                    Chiptune.shared.sfx(.coin)
                } else {
                    showToast(t("mac.breath.toast.stillopen", name))
                }
            }
        case .launch(let id, let act):
            guard let item = r.launch.first(where: { $0.id == id }) else { showToast(t("mac.breath.toast.stale")); return }
            Task {
                if item.needsAdmin {
                    guard await ensureAdmin(t("mac.breath.pw.reason")) else { return }
                }
                let o = await Task.detached(priority: .userInitiated) { LaunchItems.perform(item, act) }.value
                let fresh = await Task.detached(priority: .utility) { LaunchItems.scan().items }.value
                breath?.launch = fresh
                if o.cancelled { showToast(t("mac.err.pwcancel")); return }
                if !o.ok {
                    let why = o.output.split(separator: "\n").last.map(String.init) ?? ""
                    showToast(t("mac.breath.toast.failed", why))
                    Chiptune.shared.sfx(.error)
                    return
                }
                switch act {
                case .stop: showToast(t("mac.breath.toast.stopped", item.name))
                case .disable: showToast(t("mac.breath.toast.disabled", item.name))
                case .enable: showToast(t("mac.breath.toast.enabled", item.name))
                }
                Chiptune.shared.sfx(.coin)
                if act != .enable {
                    try? await Task.sleep(nanoseconds: 1_000_000_000)
                    reevaluateBreath(r.procs.filter { $0.launchLabel == item.label })
                }
            }
        }
    }
}
