import Foundation

/// Agents and services that start by themselves (docs/RISORSE.md, 🔁 and «Non avviare più da solo»).
/// Apple's own (com.apple.*) are never listed.
struct LaunchItem: Identifiable, Hashable {
    enum Scope: String {
        /// ~/Library/LaunchAgents: only this user, no password.
        case user
        /// /Library/LaunchAgents: every user, but it runs in this user's session: no password.
        case agent
        /// /Library/LaunchDaemons: runs as root, the administrator password is needed.
        case daemon
    }

    var id: String { scope.rawValue + "/" + label }
    let label: String
    let plist: URL
    let scope: Scope
    /// Program or first ProgramArguments entry.
    let program: String?
    var loaded: Bool
    var pid: Int32?
    var disabled: Bool

    var needsAdmin: Bool { scope == .daemon }
    var name: String {
        if let p = program { return (p as NSString).lastPathComponent }
        return label
    }
}

enum LaunchItems {
    static let launchctl = "/bin/launchctl"

    struct Scan {
        var items: [LaunchItem] = []
        /// pid → label of the running jobs in this user's session (from `launchctl list`).
        var pidLabels: [Int32: String] = [:]
    }

    static var uid: UInt32 { getuid() }
    static var userDomain: String { "gui/\(uid)" }

    static func domain(_ s: LaunchItem.Scope) -> String { s == .daemon ? "system" : userDomain }

    static func scan() -> Scan {
        var out = Scan()
        let home = FileManager.default.homeDirectoryForCurrentUser
        let dirs: [(URL, LaunchItem.Scope)] = [
            (home.appendingPathComponent("Library/LaunchAgents"), .user),
            (URL(fileURLWithPath: "/Library/LaunchAgents"), .agent),
            (URL(fileURLWithPath: "/Library/LaunchDaemons"), .daemon)
        ]
        // running jobs of this session: "PID\tStatus\tLabel"
        var userLoaded: [String: Int32?] = [:]
        for line in Shell.run(launchctl, ["list"]).output.split(separator: "\n").dropFirst() {
            let cols = line.split(separator: "\t", omittingEmptySubsequences: false)
            guard cols.count >= 3 else { continue }
            let label = String(cols[2])
            let pid = Int32(cols[0])
            userLoaded[label] = .some(pid)
            if let p = pid, !label.hasPrefix("com.apple.") { out.pidLabels[p] = label }
        }
        let userDisabled = disabledSet(userDomain)
        let systemDisabled = disabledSet("system")
        for (dir, scope) in dirs {
            let files = (try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)) ?? []
            for f in files where f.pathExtension == "plist" {
                guard let data = try? Data(contentsOf: f),
                      let dict = (try? PropertyListSerialization.propertyList(from: data, options: [], format: nil)) as? [String: Any],
                      let label = dict["Label"] as? String, !label.hasPrefix("com.apple.") else { continue }
                let program = (dict["Program"] as? String) ?? (dict["ProgramArguments"] as? [String])?.first
                let plistDisabled = (dict["Disabled"] as? Bool) ?? false
                var loaded = false
                var pid: Int32?
                if scope == .daemon {
                    let r = Shell.run(launchctl, ["print", "system/\(label)"])
                    loaded = r.status == 0
                    if loaded, let line = r.output.split(separator: "\n").first(where: { $0.trimmingCharacters(in: .whitespaces).hasPrefix("pid = ") }) {
                        pid = Int32(line.trimmingCharacters(in: .whitespaces).dropFirst(6))
                    }
                } else if let p = userLoaded[label] {
                    loaded = true
                    pid = p
                }
                let overrides = scope == .daemon ? systemDisabled : userDisabled
                let disabled = overrides[label] ?? plistDisabled
                out.items.append(LaunchItem(label: label, plist: f, scope: scope, program: program,
                                            loaded: loaded, pid: pid, disabled: disabled))
            }
        }
        out.items.sort { ($0.loaded ? 0 : 1, $0.label.lowercased()) < ($1.loaded ? 0 : 1, $1.label.lowercased()) }
        return out
    }

    /// `launchctl print-disabled`: `"label" => true|false` (macOS 12) or `=> disabled|enabled` (later).
    static func disabledSet(_ domain: String) -> [String: Bool] {
        var out: [String: Bool] = [:]
        for line in Shell.run(launchctl, ["print-disabled", domain]).output.split(separator: "\n") {
            let parts = line.components(separatedBy: "=>")
            guard parts.count == 2 else { continue }
            let label = parts[0].trimmingCharacters(in: .whitespaces).trimmingCharacters(in: CharacterSet(charactersIn: "\""))
            let v = parts[1].trimmingCharacters(in: .whitespaces)
            guard !label.isEmpty else { continue }
            out[label] = v.hasPrefix("true") || v.hasPrefix("disabled")
        }
        return out
    }

    enum Action { case stop, disable, enable }

    /// The launchctl commands of an action (argv without the launchctl path).
    static func commands(_ item: LaunchItem, _ action: Action) -> [[String]] {
        let d = domain(item.scope)
        let target = "\(d)/\(item.label)"
        switch action {
        case .stop: return [["bootout", target]]
        case .disable: return [["disable", target], ["bootout", target]]
        case .enable: return [["enable", target], ["bootstrap", d, item.plist.path]]
        }
    }

    struct Outcome { var ok: Bool; var cancelled: Bool; var output: String }

    /// Runs an action. Daemons go through Admin (the caller asks the password first with ensureAdmin).
    /// «Not loaded» after bootout and «already loaded» after bootstrap are fine.
    static func perform(_ item: LaunchItem, _ action: Action) -> Outcome {
        let cmds = commands(item, action)
        if item.needsAdmin {
            func q(_ s: String) -> String { "'" + s.replacingOccurrences(of: "'", with: "'\\''") + "'" }
            let lines = cmds.enumerated().map { i, c -> String in
                let line = ([launchctl] + c).map(q).joined(separator: " ")
                // only the first command decides (bootout of a stopped job, bootstrap of a loaded one may complain)
                return i == 0 ? line + " || exit 1" : line + " || true"
            }
            let o = Admin.run(lines, prompt: t("mac.breath.prompt"))
            return Outcome(ok: o.ok, cancelled: o.cancelled, output: o.output)
        }
        var out = ""
        for (i, c) in cmds.enumerated() {
            let r = Shell.run(launchctl, c, mergeStderr: true)
            out += r.output
            if i == 0 && r.status != 0 {
                // stopping something that is not running is not an error
                let notRunning = c.first == "bootout" && (r.output.contains("No such process") || r.output.contains("Could not find"))
                if !notRunning { return Outcome(ok: false, cancelled: false, output: r.output) }
            }
        }
        return Outcome(ok: true, cancelled: false, output: out)
    }
}
