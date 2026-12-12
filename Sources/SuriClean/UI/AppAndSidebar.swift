import SwiftUI
import AppKit

@main
struct SuriCleanApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var delegate
    @StateObject private var model = AppModel()

    init() {
        // Started as the admin helper for another user's folder? Do the job without UI and quit.
        HelperMode.runIfRequested()
        // `--breath-self-test` / `--breath-live`: checks of «Fiato corto» without UI (docs/RISORSE.md)
        BreathSelfTest.runIfRequested()
    }

    var body: some Scene {
        WindowGroup("SuriClean") {
            ContentView().environmentObject(model)
                .id(model.lang)
                .environment(\.layoutDirection, L10n.shared.isRTL ? .rightToLeft : .leftToRight)
                .environment(\.locale, L10n.shared.locale)
        }
        .windowStyle(.hiddenTitleBar)
        .commands {
            CommandGroup(replacing: .newItem) {}
            CommandMenu("Suri") {
                Button(t("mac.menu.scanall")) { model.scanAll() }.keyboardShortcut("r")
                Button(t("mac.menu.home")) { model.open(nil) }.keyboardShortcut("0")
                Button(t("mac.menu.checkupd")) { Task { await model.checkForUpdates(manual: true) } }
                Button(model.muted ? t("mac.menu.musicon") : t("mac.menu.musicoff")) { model.muted.toggle() }.keyboardShortcut("m")
                Divider()
                Button(t("mac.menu.emptytrash")) { model.askEmptyTrash = true }
                Divider()
                Menu(t("mac.lang.title")) {
                    Button((model.langChoice == nil ? "✓ " : "") + t("mac.lang.auto")) { model.setLanguage(nil) }
                    Divider()
                    ForEach(L10n.shared.languages, id: \.code) { l in
                        Button((model.langChoice == l.code ? "✓ " : "") + l.name) { model.setLanguage(l.code) }
                    }
                }
            }
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)
    }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
    func applicationWillTerminate(_ notification: Notification) {
        // a downloaded update is swapped in right after we quit
        Updater.pendingApply?()
        Updater.pendingApply = nil
    }
}

struct ContentView: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        ZStack {
            KawaiiBackground()
            HStack(spacing: 0) {
                Sidebar()
                ZStack {
                    if model.selectedCategory == .breath {
                        BreathView()
                            .transition(.asymmetric(insertion: .move(edge: .trailing).combined(with: .opacity), removal: .opacity))
                    } else if let cat = model.selectedCategory {
                        CategoryDetailView(category: cat)
                            .id(cat)
                            .transition(.asymmetric(insertion: .move(edge: .trailing).combined(with: .opacity), removal: .opacity))
                    } else {
                        DashboardView()
                            .transition(.asymmetric(insertion: .move(edge: .leading).combined(with: .opacity), removal: .opacity))
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            if let toast = model.toast {
                VStack {
                    Spacer()
                    Text(toast)
                        .font(Theme.font(13.5, .bold))
                        .foregroundColor(Theme.cocoa)
                        .padding(.horizontal, 18).padding(.vertical, 11)
                        .kawaiiCard(color: Theme.lemon, radius: 18)
                        .padding(.bottom, 24)
                }
                .transition(.move(edge: .bottom).combined(with: .opacity))
            }
            if let busy = model.busy {
                LoadingOverlay(state: busy)
                    .transition(.opacity.combined(with: .scale(scale: 0.92)))
            }
            if let r = model.squeezeRun {
                SqueezeOverlay(run: r)
                    .transition(.opacity.combined(with: .scale(scale: 0.92)))
            }
            if let c = model.celebration {
                CelebrationOverlay(c: c)
                    .transition(.opacity.combined(with: .scale(scale: 0.85)))
            }
            if let p = model.passwordPrompt {
                PasswordOverlay(prompt: p)
                    .transition(.opacity.combined(with: .scale(scale: 0.92)))
            }
            if model.needsConsent {
                ConsentOverlay()
                    .transition(.opacity)
            }
        }
        .foregroundColor(Theme.cocoa)
        .animation(.spring(response: 0.45, dampingFraction: 0.82), value: model.selectedCategory)
        .animation(.easeInOut(duration: 0.25), value: model.busy != nil)
        .animation(.spring(response: 0.5, dampingFraction: 0.7), value: model.celebration?.id)
        .animation(.spring(), value: model.toast)
        .preferredColorScheme(.light)
        .frame(minWidth: 1060, minHeight: 690)
        .onAppear { model.start() }
        .confirmationDialog(t("mac.scope.title"), isPresented: $model.askScanScope, titleVisibility: .visible) {
            Button(t("mac.scope.mine")) { model.scanAll(full: false) }
            Button(t("mac.scope.all")) { model.scanAll(full: true) }
            Button(t("mac.common.cancel"), role: .cancel) {}
        } message: {
            Text(t("mac.scope.msg"))
        }
        .sheet(isPresented: $model.showFDAGuide) { FDAGuide().environmentObject(model) }
        .sheet(isPresented: $model.showQuickClean) { QuickCleanSheet().environmentObject(model) }
        .sheet(isPresented: $model.showGrowth) { GrowthSheet().environmentObject(model) }
        .alert(t("mac.trash.ask"), isPresented: $model.askEmptyTrash) {
            Button(t("mac.common.cancel"), role: .cancel) {}
            Button(t("mac.trash.forever"), role: .destructive) { model.emptyTrash() }
        } message: {
            Text(t("mac.trash.msg", Fmt.bytes(model.trashSize)))
        }
    }
}

// MARK: - Sidebar

struct Sidebar: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                MeerkatView(activity: model.busy?.activity ?? .idle, size: 56)
                VStack(alignment: .leading, spacing: 1) {
                    Text("SuriClean").font(Theme.font(21, .heavy))
                    Text(t("mac.brand.tagline")).font(Theme.font(11, .semibold)).opacity(0.55)
                }
            }
            .padding(.top, 26)
            .padding(.bottom, 4)

            SidebarRow(icon: "house.fill", title: t("mac.side.home"), color: Theme.lemon,
                       selected: model.selectedCategory == nil, trailing: nil) { model.open(nil) }

            Text(t("mac.side.zones")).font(Theme.font(10, .heavy)).opacity(0.4).padding(.top, 6).padding(.leading, 8)

            ScrollView(showsIndicators: false) {
                VStack(spacing: 3) {
                    ForEach(CleanCategory.allCases) { cat in
                        SidebarRow(icon: cat.icon, title: cat.title, color: cat.color,
                                   selected: model.selectedCategory == cat,
                                   trailing: trailing(cat)) { model.open(cat) }
                    }
                }
            }

            UpdatePill()
            LevelCard()

            HStack {
                Button(action: { model.muted.toggle(); Chiptune.shared.sfx(.pop) }) {
                    Image(systemName: model.muted ? "speaker.slash.fill" : "music.note")
                        .font(.system(size: 13, weight: .bold))
                }
                .buttonStyle(.plain)
                .opacity(0.7)
                .help(model.muted ? t("mac.music.paused") : t("mac.music.on"))
                Spacer(minLength: 4)
                LanguagePicker()
            }
            .padding(.horizontal, 8)
            HStack(spacing: 10) {
                Button(action: { model.openLegal(.terms) }) {
                    Text(t("legal.link.title")).font(Theme.font(10.5, .bold)).underline()
                }
                .buttonStyle(.plain)
                .opacity(0.55)
                Spacer(minLength: 0)
                Button(action: { Share.show() }) {
                    Label(t("site.share"), systemImage: "square.and.arrow.up").font(Theme.font(10.5, .bold))
                }
                .buttonStyle(.plain)
                .opacity(0.7)
                .help(t("site.share_text"))
            }
            .padding(.horizontal, 8)
            .padding(.bottom, 10)
        }
        .padding(.horizontal, 12)
        .frame(width: 252)
        .background(Color.white.opacity(0.5))
        .sheet(isPresented: $model.showLegal) { LegalSheet().environmentObject(model) }
    }

    /// Size found in a zone; for «Fiato corto» how many are out of breath (it frees no disk).
    private func trailing(_ cat: CleanCategory) -> String? {
        if cat == .breath {
            guard let r = model.breath else { return nil }
            return r.flagged.isEmpty ? "🌸" : "\(r.flagged.count)"
        }
        return model.results[cat].map { _ in Fmt.bytes(model.displayTotal(cat)) }
    }
}

struct SidebarRow: View {
    let icon: String
    let title: String
    let color: Color
    let selected: Bool
    let trailing: String?
    let action: () -> Void
    @State private var hover = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                ZStack {
                    RoundedRectangle(cornerRadius: 9, style: .continuous).fill(selected ? color : color.opacity(0.22))
                    Image(systemName: icon).font(.system(size: 12.5, weight: .bold)).foregroundColor(selected ? .white : color.darker)
                }
                .frame(width: 28, height: 28)
                .rotationEffect(.degrees(hover ? -8 : 0))
                Text(title).font(Theme.font(13, .bold)).lineLimit(1)
                Spacer(minLength: 4)
                if let trailing = trailing {
                    Text(trailing)
                        .font(Theme.font(10.5, .heavy))
                        .foregroundColor(color.darker)
                        .padding(.horizontal, 7).padding(.vertical, 2)
                        .background(Capsule().fill(color.opacity(0.18)))
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)
            .background(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .fill(selected ? Color.white : (hover ? Color.white.opacity(0.7) : Color.clear))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .strokeBorder(selected ? color : Color.clear, lineWidth: 2)
            )
            .contentShape(Rectangle())
            .offset(x: hover && !selected ? 3 : 0)
        }
        .buttonStyle(.plain)
        .onHover { h in
            withAnimation(.spring(response: 0.25, dampingFraction: 0.55)) { hover = h }
            if h { Chiptune.shared.sfx(.blip) }
        }
    }
}

struct LevelCard: View {
    @EnvironmentObject var model: AppModel
    var body: some View {
        let lv = model.level
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(lv.emoji).font(.system(size: 20))
                VStack(alignment: .leading, spacing: 0) {
                    Text(lv.title).font(Theme.font(13, .heavy))
                    Text(t("mac.level.freed", Fmt.bytes(model.totalFreed))).font(Theme.font(10.5, .semibold)).opacity(0.6)
                }
            }
            StripedProgress(progress: max(0.04, lv.progress), color: Theme.mint).frame(height: 9)
            Text(lv.next).font(Theme.font(10, .semibold)).opacity(0.5)
        }
        .padding(12)
        .kawaiiCard(color: Theme.mint, radius: 16)
        .padding(.vertical, 6)
    }
}


struct UpdatePill: View {
    @EnvironmentObject var model: AppModel
    var body: some View {
        Group {
            switch model.updateState {
            case .ready:
                Button(action: { model.installUpdateNow() }) {
                    HStack(spacing: 8) {
                        Text("✨").font(.system(size: 18))
                        VStack(alignment: .leading, spacing: 0) {
                            Text(t("mac.upd.new", model.update?.version ?? "")).font(Theme.font(12.5, .heavy))
                            Text(t("mac.upd.restart")).font(Theme.font(10.5, .bold)).opacity(0.75)
                        }
                        Spacer()
                    }
                    .foregroundColor(.white)
                    .padding(10)
                    .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Theme.pink))
                }
                .buttonStyle(.plain)
            case .downloading:
                HStack(spacing: 8) {
                    ProgressView().scaleEffect(0.6).frame(width: 16, height: 16)
                    Text(t("mac.upd.downloading", model.update?.version ?? "")).font(Theme.font(11.5, .bold)).opacity(0.7)
                }
                .padding(.horizontal, 8)
            case .failed(let msg):
                Button(action: { Task { await model.downloadUpdate() } }) {
                    Text(t("mac.upd.failed")).font(Theme.font(11.5, .bold)).foregroundColor(Theme.coral.darker)
                }
                .buttonStyle(.plain)
                .help(msg)
                .padding(.horizontal, 8)
            default:
                HStack(spacing: 6) {
                    Button(action: { Task { await model.checkForUpdates(manual: true) } }) {
                        Text(model.updateState == .checking ? t("mac.upd.checking") : t("mac.upd.check", Updater.currentVersion))
                            .font(Theme.font(10.5, .bold)).opacity(0.5)
                    }
                    .buttonStyle(.plain)
                    Spacer()
                    Toggle(t("mac.upd.auto"), isOn: $model.autoUpdate)
                        .toggleStyle(.switch).controlSize(.mini)
                        .font(Theme.font(10, .bold))
                        .help(t("mac.upd.autohelp"))
                }
                .padding(.horizontal, 8)
            }
        }
    }
}


/// 🌐 + the language in use; opens the list of every language by its own name.
struct LanguagePicker: View {
    @EnvironmentObject var model: AppModel
    var body: some View {
        Menu {
            Button((model.langChoice == nil ? "✓ " : "") + t("mac.lang.auto")) { model.setLanguage(nil) }
            Divider()
            ForEach(L10n.shared.languages, id: \.code) { l in
                Button((model.langChoice == l.code ? "✓ " : "") + l.name) { model.setLanguage(l.code) }
            }
        } label: {
            Text("🌐 " + L10n.shared.nativeName).font(Theme.font(11.5, .bold))
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
        .opacity(0.75)
        .help(t("mac.lang.title"))
    }
}

/// «Condividi»: the system share menu with the link to SuriClean's site.
enum Share {
    static let url = URL(string: "https://marketto.github.io/suriclean/")!

    static func show() {
        let picker = NSSharingServicePicker(items: [t("site.share_text"), url])
        guard let win = NSApp.keyWindow, let view = win.contentView else {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(url.absoluteString, forType: .string)
            return
        }
        let p = view.convert(win.mouseLocationOutsideOfEventStream, from: nil)
        picker.show(relativeTo: NSRect(x: p.x, y: p.y, width: 1, height: 1), of: view, preferredEdge: .maxY)
        Chiptune.shared.sfx(.pop)
    }
}
