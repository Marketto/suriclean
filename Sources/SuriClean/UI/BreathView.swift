import SwiftUI
import AppKit

/// «Fiato corto» (docs/RISORSE.md): memory pressure on top, then who is out of breath, what starts
/// by itself and, only to explain, what belongs to macOS. Every action asks first.

struct BreathAsk: Identifiable {
    let id = UUID()
    let title: String
    let message: String
    let ok: String
    let action: BreathAction
}

extension BreathFlag {
    var color: Color {
        switch self {
        case .cpu: return Theme.coral
        case .ghost: return Theme.lilac
        case .mem: return Theme.orange
        case .grow: return Theme.pink
        case .boot: return Theme.sky
        case .system: return Theme.mint
        }
    }
}

enum BreathFmt {
    /// «3 giorni», «2 ore», «5 minuti» in the app's language.
    static func duration(_ s: Double) -> String {
        let f = DateComponentsFormatter()
        var cal = Calendar.current
        cal.locale = L10n.shared.locale
        f.calendar = cal
        f.unitsStyle = .full
        f.maximumUnitCount = 1
        f.allowedUnits = s >= 86400 ? [.day] : s >= 3600 ? [.hour] : s >= 60 ? [.minute] : [.second]
        return f.string(from: max(1, s)) ?? ""
    }

    /// Percent of one core (can be over 100 % with several cores).
    static func pct(_ v: Double) -> String {
        let f = NumberFormatter()
        f.numberStyle = .percent
        f.locale = L10n.shared.locale
        f.maximumFractionDigits = v > 0 && v < 10 ? 1 : 0
        return f.string(from: NSNumber(value: v / 100)) ?? "\(Int(v)) %"
    }

    static func userName(_ uid: UInt32) -> String {
        guard let pw = getpwuid(uid) else { return "\(uid)" }
        return String(cString: pw.pointee.pw_name)
    }

    /// Plain words for the well-known pieces of macOS.
    static func systemNote(_ g: BreathGroup) -> String {
        if g.uid != getuid() && g.uid != 0 {
            // a person's account, not a system one like _windowserver
            let n = userName(g.uid)
            if !n.hasPrefix("_") { return t("mac.breath.sys.otheruser", n) }
        }
        let n = g.name
        let key: String?
        switch n {
        case "kernel_task": key = "kernel"
        case "WindowServer": key = "windowserver"
        case "mds", "mds_stores", "mdworker", "mdworker_shared", "mdsync", "corespotlightd": key = "spotlight"
        case "backupd", "backupd-helper": key = "timemachine"
        case "softwareupdated", "SoftwareUpdateNotificationManager": key = "update"
        case "photoanalysisd", "photolibraryd", "mediaanalysisd": key = "photos"
        case "cloudd", "bird", "fileproviderd": key = "icloud"
        case "launchd": key = "launchd"
        case "coreaudiod": key = "audio"
        case "syspolicyd": key = "syspolicy"
        case "XprotectService", "XProtect", "MRT": key = "xprotect"
        case "trustd": key = "trustd"
        case "logd": key = "logd"
        case "nsurlsessiond": key = "nsurlsessiond"
        default: key = nil
        }
        return key.map { t("mac.breath.sys.\($0)") } ?? t("mac.breath.sys.other")
    }

    static func isKnownSystem(_ g: BreathGroup) -> Bool { systemNote(g) != t("mac.breath.sys.other") }
}

struct BreathView: View {
    @EnvironmentObject var model: AppModel
    @State private var ask: BreathAsk?
    @State private var showOthers = false
    private let cat = CleanCategory.breath

    var body: some View {
        VStack(spacing: 0) {
            header
            if let r = model.breath {
                ScrollView {
                    VStack(alignment: .leading, spacing: 12) {
                        if model.breathObserving { observingBar.padding(.bottom, 4) }
                        BreathPressureCard(report: r)
                        flaggedSection(r)
                        othersSection(r)
                        bootSection(r)
                        systemSection(r)
                    }
                    .padding(.horizontal, 24)
                    .padding(.vertical, 12)
                }
            } else if model.breathObserving {
                observingState
            } else {
                firstState
            }
        }
        .alert(ask?.title ?? "", isPresented: Binding(get: { ask != nil }, set: { if !$0 { ask = nil } }), presenting: ask) { a in
            Button(t("mac.common.cancel"), role: .cancel) {}
            Button(a.ok, role: .destructive) { model.breathPerform(a.action) }
        } message: { a in
            Text(a.message)
        }
    }

    @ViewBuilder private func flaggedSection(_ r: BreathReport) -> some View {
        sectionTitle(t("mac.breath.section.flagged"), nil)
        if r.flagged.isEmpty {
            note(t("mac.breath.section.flagged.none"))
        }
        ForEach(r.flagged) { g in BreathGroupRow(group: g, report: r, ask: $ask) }
    }

    @ViewBuilder private func othersSection(_ r: BreathReport) -> some View {
        let others = r.others
        if !others.isEmpty {
            Button(action: {
                withAnimation(.spring(response: 0.3, dampingFraction: 0.8)) { showOthers.toggle() }
                Chiptune.shared.sfx(.blip)
            }) {
                HStack(spacing: 6) {
                    Image(systemName: "chevron.right").font(.system(size: 11, weight: .heavy))
                        .rotationEffect(.degrees(showOthers ? 90 : 0))
                    Text(t("mac.breath.section.others", others.count)).font(Theme.font(13, .heavy))
                }
                .foregroundColor(cat.color.darker)
            }
            .buttonStyle(.plain)
            .padding(.top, 4)
            if showOthers {
                ForEach(Array(others.prefix(40))) { g in BreathGroupRow(group: g, report: r, ask: $ask) }
            }
        }
    }

    @ViewBuilder private func bootSection(_ r: BreathReport) -> some View {
        sectionTitle(t("mac.breath.section.boot"), t("mac.breath.section.boot.sub"))
        if r.launch.isEmpty { note(t("mac.breath.section.boot.none")) }
        ForEach(r.launch) { it in BreathLaunchRow(item: it, ask: $ask) }
    }

    @ViewBuilder private func systemSection(_ r: BreathReport) -> some View {
        let sys = shownSystem(r)
        if !sys.isEmpty {
            sectionTitle(t("mac.breath.section.system"), t("mac.breath.section.system.sub"))
            ForEach(sys) { g in BreathSystemRow(group: g, ram: r.ram) }
        }
    }

    /// System groups worth a word: busy, big, or well known and doing something.
    private func shownSystem(_ r: BreathReport) -> [BreathGroup] {
        let ramD = Double(max(r.ram, 1))
        let l = r.system.filter { g in
            g.flags.count > 1 || g.cpuNow >= 5 || Double(g.memory) >= 0.05 * ramD
                || (BreathFmt.isKnownSystem(g) && (g.cpuNow >= 1 || Double(g.memory) >= 0.01 * ramD))
        }
        return Array(l.sorted { $0.cpuNow != $1.cpuNow ? $0.cpuNow > $1.cpuNow : $0.memory > $1.memory }.prefix(10))
    }

    private var header: some View {
        HStack(alignment: .top, spacing: 14) {
            IconBlob(symbol: cat.icon, color: cat.color, size: 58)
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    Text(cat.title).font(Theme.font(26, .heavy))
                    RiskTag(risk: cat.risk)
                }
                Text(cat.explain)
                    .font(Theme.font(12.5, .medium)).opacity(0.68)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 8)
            Button(action: { model.observeBreath() }) {
                Label(t("mac.breath.observe"), systemImage: "arrow.clockwise")
            }
            .buttonStyle(BubblyButtonStyle(color: Theme.sky))
            .disabled(model.breathObserving)
            .padding(.top, 4)
            MeerkatView(activity: model.breathObserving ? .lookout : .detective, size: 96)
        }
        .padding(.horizontal, 24)
        .padding(.top, 30)
        .padding(.bottom, 10)
    }

    private var progressBar: some View {
        TimelineView(.periodic(from: Date(), by: 0.5)) { tl in
            let since = model.breathSince ?? tl.date
            StripedProgress(progress: min(max(tl.date.timeIntervalSince(since) / max(model.breathWindow, 1), 0.02), 1), color: cat.color)
        }
        .frame(height: 12)
    }

    private var observingBar: some View {
        HStack(spacing: 12) {
            Text(t("mac.breath.observing", Int(model.breathWindow))).font(Theme.font(12.5, .bold))
            progressBar
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(cat.color.opacity(0.1)))
    }

    private var observingState: some View {
        VStack(spacing: 14) {
            Spacer()
            MeerkatView(activity: .lookout, size: 170)
            Text(t("mac.breath.observing", Int(model.breathWindow))).font(Theme.font(19, .heavy))
            progressBar.frame(width: 320)
            Text(t("mac.breath.observing.detail"))
                .font(Theme.font(12, .medium)).opacity(0.6)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 420)
            Spacer()
        }
        .frame(maxWidth: .infinity)
    }

    private var firstState: some View {
        VStack(spacing: 14) {
            Spacer()
            MeerkatView(activity: .detective, size: 170)
            Text(t("mac.breath.first", Int(BreathSampler.windowSeconds))).font(Theme.font(17, .heavy))
                .multilineTextAlignment(.center)
                .frame(maxWidth: 460)
            Button(action: { model.observeBreath() }) { Label(t("mac.breath.btn.start"), systemImage: "pawprint.fill") }
                .buttonStyle(BubblyButtonStyle(color: cat.color, big: true))
            Spacer()
        }
        .frame(maxWidth: .infinity)
    }

    private func sectionTitle(_ title: String, _ sub: String?) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(Theme.font(18, .heavy))
            if let s = sub { Text(s).font(Theme.font(11.5, .medium)).opacity(0.55) }
        }
        .padding(.top, 8)
    }

    private func note(_ s: String) -> some View {
        Text(s).font(Theme.font(12.5, .semibold)).opacity(0.65)
            .padding(.vertical, 6)
    }
}

// MARK: - Pressure

struct BreathPressureCard: View {
    let report: BreathReport

    private var level: (color: Color, text: String) {
        switch report.pressure {
        case 1: return (Theme.mint, t("mac.breath.pressure.ok"))
        case 2: return (Theme.orange, t("mac.breath.pressure.warn"))
        case 4: return (Theme.coral, t("mac.breath.pressure.crit"))
        default: return (Theme.lilac, t("mac.breath.pressure.unknown"))
        }
    }

    var body: some View {
        let lv = level
        HStack(spacing: 16) {
            ZStack {
                Circle().fill(lv.color.opacity(0.25))
                Circle().fill(lv.color).frame(width: 20, height: 20)
            }
            .frame(width: 46, height: 46)
            VStack(alignment: .leading, spacing: 2) {
                Text(t("mac.breath.pressure")).font(Theme.font(12, .bold)).opacity(0.6)
                Text(lv.text).font(Theme.font(19, .heavy)).foregroundColor(lv.color.darker)
            }
            Spacer()
            VStack(alignment: .trailing, spacing: 3) {
                Text(t("mac.breath.ram", Fmt.bytes(report.ram))).font(Theme.font(12.5, .bold))
                Text(t("mac.breath.swap", Fmt.bytes(report.swapUsed))).font(Theme.font(12.5, .bold))
                    .foregroundColor(report.swapUsed >= 1_073_741_824 ? Theme.orange.darker : Theme.cocoa)
                Text(t("mac.breath.when", Fmt.relative(min(report.date, Date().addingTimeInterval(-1))), Int(report.window.rounded())))
                    .font(Theme.font(10.5, .medium)).opacity(0.5)
            }
        }
        .padding(16)
        .kawaiiCard(color: lv.color)
    }
}

// MARK: - An app (or executable) and its processes

struct BreathGroupRow: View {
    let group: BreathGroup
    let report: BreathReport
    @Binding var ask: BreathAsk?
    @EnvironmentObject var model: AppModel
    @State private var open = false

    private var color: Color { group.sortedFlags.first(where: { $0 != .system })?.color ?? Theme.sky }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 12) {
                icon.frame(width: 34, height: 34)
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Text(group.name).font(Theme.font(14, .bold)).lineLimit(1)
                        ForEach(group.sortedFlags, id: \.self) { f in Pill(text: f.label, color: f.color) }
                    }
                    Text(t("mac.breath.row", BreathFmt.duration(group.elapsed), BreathFmt.pct(group.cpuLife),
                           BreathFmt.pct(group.cpuNow), Fmt.bytes(group.memory)))
                        .font(Theme.font(11.5, .medium)).opacity(0.65)
                        .fixedSize(horizontal: false, vertical: true)
                    if group.flags.contains(.grow) {
                        Text(t("mac.breath.grew", Fmt.bytes(group.growth), Int(report.window.rounded())))
                            .font(Theme.font(11, .semibold)).foregroundColor(BreathFlag.grow.color.darker)
                    }
                }
                Spacer(minLength: 6)
                Button(action: { withAnimation(.spring(response: 0.3, dampingFraction: 0.8)) { open.toggle() }; Chiptune.shared.sfx(.blip) }) {
                    HStack(spacing: 4) {
                        Text(tp("mac.breath.procs", group.procs.count, group.procs.count)).font(Theme.font(11, .bold)).opacity(0.6)
                        Image(systemName: "chevron.right")
                            .font(.system(size: 11, weight: .heavy))
                            .rotationEffect(.degrees(open ? 90 : 0))
                    }
                    .foregroundColor(color.darker)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            actions
            if open {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(group.procs, id: \.pid) { p in procLine(p) }
                }
                .padding(.leading, 46)
                .transition(.opacity.combined(with: .move(edge: .top)))
            }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(Color.white.opacity(0.82)))
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(color.opacity(group.isFlagged ? 0.45 : 0.15), lineWidth: 2))
    }

    @ViewBuilder private var icon: some View {
        if let app = group.appPath {
            FileIcon(url: URL(fileURLWithPath: app))
        } else {
            IconBlob(symbol: "terminal.fill", color: color, size: 34)
        }
    }

    private var revealURL: URL? {
        if let a = group.appPath { return URL(fileURLWithPath: a) }
        if let p = group.procs.first?.path, !p.isEmpty { return URL(fileURLWithPath: p) }
        return nil
    }

    private var actions: some View {
        let items = report.items(for: group)
        let tried = model.breathTried.contains(group.id)
        return HStack(spacing: 8) {
            Button(t("mac.breath.btn.close")) {
                ask = BreathAsk(title: t("mac.breath.ask.close", group.name), message: t("mac.breath.ask.close.msg"),
                                ok: t("mac.breath.btn.close"), action: .close(group: group.id, pid: nil))
            }
            .buttonStyle(BubblyButtonStyle(color: Theme.mint))
            Button(t("mac.breath.btn.force")) {
                ask = BreathAsk(title: t("mac.breath.ask.force", group.name), message: t("mac.breath.ask.force.msg"),
                                ok: t("mac.breath.btn.force"), action: .force(group: group.id, pid: nil))
            }
            .buttonStyle(BubblyButtonStyle(color: Theme.coral))
            .opacity(tried ? 1 : 0.75)
            .help(t("mac.breath.force.help"))
            ForEach(items) { it in
                if it.loaded {
                    Button(t("mac.breath.btn.stop")) { ask = BreathLaunchRow.stopAsk(it) }
                        .buttonStyle(BubblyButtonStyle(color: Theme.sky))
                }
                if !it.disabled {
                    Button(t("mac.breath.btn.disable")) { ask = BreathLaunchRow.disableAsk(it) }
                        .buttonStyle(BubblyButtonStyle(color: Theme.lilac))
                }
            }
            Spacer(minLength: 0)
            if let u = revealURL {
                RoundIconButton(symbol: "magnifyingglass", color: color.darker) {
                    NSWorkspace.shared.activateFileViewerSelecting([u])
                }
                .help(t("mac.reveal"))
            }
        }
        .padding(.leading, 46)
    }

    private func procLine(_ p: BreathProc) -> some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 6) {
                    Text(p.name).font(Theme.font(12, .bold)).lineLimit(1)
                    if group.ghostPIDs.contains(p.pid) { Pill(text: BreathFlag.ghost.label, color: BreathFlag.ghost.color) }
                    if !p.parentAlive { Pill(text: t("mac.breath.orphan"), color: Theme.lilac) }
                    if !p.ports.isEmpty {
                        Pill(text: t("mac.breath.ports", p.ports.map(String.init).joined(separator: ", ")), color: Theme.sky)
                    }
                }
                Text(t("mac.breath.proc", Int(p.pid), BreathFmt.pct(p.cpuNow), Fmt.bytes(p.memory), BreathFmt.duration(p.elapsed)))
                    .font(Theme.font(10.5, .medium)).opacity(0.55)
                    .lineLimit(1).truncationMode(.middle)
            }
            Spacer(minLength: 6)
            if group.procs.count > 1 {
                RoundIconButton(symbol: "xmark", color: Theme.mint.darker) {
                    ask = BreathAsk(title: t("mac.breath.ask.close", "\(p.name) (\(p.pid))"), message: t("mac.breath.ask.close.msg"),
                                    ok: t("mac.breath.btn.close"), action: .close(group: group.id, pid: p.pid))
                }
                .help(t("mac.breath.btn.close"))
                RoundIconButton(symbol: "bolt.fill", color: Theme.coral.darker) {
                    ask = BreathAsk(title: t("mac.breath.ask.force", "\(p.name) (\(p.pid))"), message: t("mac.breath.ask.force.msg"),
                                    ok: t("mac.breath.btn.force"), action: .force(group: group.id, pid: p.pid))
                }
                .help(t("mac.breath.btn.force"))
            }
        }
    }
}

// MARK: - Starts by itself

struct BreathLaunchRow: View {
    let item: LaunchItem
    @Binding var ask: BreathAsk?
    @EnvironmentObject var model: AppModel

    static func stopAsk(_ it: LaunchItem) -> BreathAsk {
        BreathAsk(title: t("mac.breath.ask.stop", it.name), message: t("mac.breath.ask.stop.msg"),
                  ok: t("mac.breath.btn.stop"), action: .launch(item: it.id, .stop))
    }
    static func disableAsk(_ it: LaunchItem) -> BreathAsk {
        BreathAsk(title: t("mac.breath.ask.disable", it.name), message: t("mac.breath.ask.disable.msg"),
                  ok: t("mac.breath.btn.disable"), action: .launch(item: it.id, .disable))
    }
    static func enableAsk(_ it: LaunchItem) -> BreathAsk {
        BreathAsk(title: t("mac.breath.ask.enable", it.name), message: t("mac.breath.ask.enable.msg"),
                  ok: t("mac.breath.btn.enable"), action: .launch(item: it.id, .enable))
    }

    private var state: (String, Color) {
        if item.disabled { return (t("mac.breath.item.disabled"), Theme.lilac) }
        return item.loaded ? (t("mac.breath.item.on"), Theme.mint) : (t("mac.breath.item.off"), Theme.cocoa)
    }

    var body: some View {
        let st = state
        HStack(spacing: 10) {
            IconBlob(symbol: "arrow.triangle.2.circlepath", color: BreathFlag.boot.color, size: 32)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(item.name).font(Theme.font(13, .bold)).lineLimit(1)
                    Pill(text: st.0, color: st.1)
                    Pill(text: t("mac.breath.scope.\(item.scope.rawValue)"), color: BreathFlag.boot.color)
                    if item.needsAdmin { Pill(text: t("mac.breath.admin"), color: Theme.orange) }
                }
                Text(item.label + (item.program.map { " · " + $0 } ?? ""))
                    .font(Theme.font(10.5, .medium)).opacity(0.55)
                    .lineLimit(1).truncationMode(.middle)
            }
            Spacer(minLength: 6)
            if item.loaded && !item.disabled {
                Button(t("mac.breath.btn.stop")) { ask = BreathLaunchRow.stopAsk(item) }
                    .buttonStyle(BubblyButtonStyle(color: Theme.sky))
            }
            if item.disabled {
                Button(t("mac.breath.btn.enable")) { ask = BreathLaunchRow.enableAsk(item) }
                    .buttonStyle(BubblyButtonStyle(color: Theme.mint))
            } else {
                Button(t("mac.breath.btn.disable")) { ask = BreathLaunchRow.disableAsk(item) }
                    .buttonStyle(BubblyButtonStyle(color: Theme.lilac))
            }
            RoundIconButton(symbol: "magnifyingglass", color: BreathFlag.boot.color.darker) {
                NSWorkspace.shared.activateFileViewerSelecting([item.plist])
            }
            .help(t("mac.reveal"))
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color.white.opacity(0.75)))
    }
}

// MARK: - System: explained, never touched

struct BreathSystemRow: View {
    let group: BreathGroup
    let ram: Int64

    var body: some View {
        HStack(spacing: 10) {
            if let app = group.appPath {
                FileIcon(url: URL(fileURLWithPath: app)).frame(width: 30, height: 30)
            } else {
                IconBlob(symbol: "shield.fill", color: BreathFlag.system.color, size: 30)
            }
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(group.name).font(Theme.font(13, .bold)).lineLimit(1)
                    ForEach(group.sortedFlags, id: \.self) { f in Pill(text: f.label, color: f.color) }
                }
                Text(BreathFmt.systemNote(group))
                    .font(Theme.font(11, .medium)).opacity(0.65)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 6)
            VStack(alignment: .trailing, spacing: 1) {
                Text(BreathFmt.pct(group.cpuNow)).font(Theme.font(13, .heavy))
                Text(Fmt.bytes(group.memory)).font(Theme.font(10.5, .semibold)).opacity(0.55)
            }
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(BreathFlag.system.color.opacity(0.08)))
    }
}
