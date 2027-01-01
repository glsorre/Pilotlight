import Charts
import SwiftUI

extension Path {
    var label: String {
        switch self {
        case .lan: "LAN"
        case .tailscaleDirect: "Tailscale direct"
        case .tailscaleRelayed: "Tailscale relayed"
        case .otherVpn: "Other VPN"
        case .internet: "Internet"
        case .unreachable: "Unreachable"
        case .asleep: "Asleep"
        }
    }

    var symbol: String {
        switch self {
        case .lan: "house"
        case .tailscaleDirect: "bolt.horizontal"
        case .tailscaleRelayed: "arrow.triangle.branch"
        case .otherVpn: "lock.shield"
        case .internet: "globe"
        case .unreachable: "wifi.slash"
        case .asleep: "moon.zzz"
        }
    }

    var answers: Bool {
        switch self {
        case .unreachable, .asleep: false
        default: true
        }
    }

    /// The host agent listens only there.
    var isTailscale: Bool {
        switch self {
        case .lan, .tailscaleDirect, .tailscaleRelayed: true
        default: false
        }
    }
}

extension SshRoute {
    var label: String {
        switch self {
        case .mesh: "Tailscale"
        case .outside: "Outside Tailscale"
        }
    }
}

extension Status {
    /// The evidence behind the state.
    var explanation: String {
        guard case .asleep(let since) = path else { return detail }
        let today = Calendar.current.isDateInToday(since)
        let time = since.formatted(date: today ? .omitted : .abbreviated, time: .shortened)
        return "Announced at \(time). \(detail)"
    }
}

extension Status? {
    var label: String { self?.path.label ?? "Checking…" }
    var symbol: String { self?.path.symbol ?? "ellipsis.circle" }
}

struct MenuBarIcon: View {
    let host: HostSettings?
    let status: Status?

    var body: some View {
        if let host {
            Image(systemName: status.symbol)
                .accessibilityLabel("Pilotlight, \(host.name): \(status.label)")
        } else {
            Image(systemName: "questionmark.circle")
                .accessibilityLabel("Pilotlight, no hosts")
        }
    }
}

/// One host in the menu-bar panel: its state, and the Wake button while it does not answer.
struct HostRow: View {
    let host: HostSettings
    let status: Status?
    @Environment(AppModel.self) private var model

    var body: some View {
        let answers = status?.path.answers == true
        HStack(spacing: 8) {
            Image(systemName: status.symbol)
                .foregroundStyle(answers ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary))
                .frame(width: 20)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(host.name).fontWeight(.medium).lineLimit(1)
                Text(status.label).font(.callout).foregroundStyle(.secondary)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 8)
            // Progress and result go below the row: they need the width.
            if model.wakes[host.id] == nil {
                WakeView(host: host).buttonStyle(.bordered).controlSize(.small)
            }
        }
    }
}

/// The Wake button, then the progress, then the result.
struct WakeView: View {
    let host: HostSettings
    @Environment(AppModel.self) private var model

    var body: some View {
        switch model.wakes[host.id] {
        case .running(let text):
            HStack {
                ProgressView().controlSize(.small)
                message(text)
                Spacer()
                Button { model.endWake(host.id) } label: { Label("Cancel", systemImage: "xmark") }
                    .accessibilityLabel("Cancel the wake of \(host.name)")
            }
        case .finished(let result):
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Image(systemName: result.outcome == .up ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                    .foregroundStyle(result.outcome == .up ? Color.green : Color.red)
                    .accessibilityHidden(true)
                message(result.message).foregroundStyle(result.outcome == .up ? Color.primary : Color.red)
            }
            HStack {
                if result.outcome != .up {
                    Button { model.wake(host) } label: { Label("Wake again", systemImage: "power") }
                }
                Button("OK") { model.endWake(host.id) }
            }
        case nil:
            if model.shownStatus(of: host.id)?.path.answers == false {
                Button { model.wake(host) } label: { Label("Wake", systemImage: "power") }
                    .help("Wake \(host.name)")
                    .accessibilityLabel("Wake \(host.name)")
            }
        }
    }

    private func message(_ text: String) -> some View {
        Text(text).font(.callout).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
    }
}

/// Why not to update VS Code now. It is about this Mac, not about one host.
struct UpdateWarnings: View {
    var showsAdvice = false
    @Environment(AppModel.self) private var model

    var body: some View {
        ForEach(model.warnings, id: \.editorId) { warning in
            VStack(alignment: .leading, spacing: 4) {
                Label(warning.text, systemImage: "exclamationmark.triangle")
                if showsAdvice { Text(warning.advice).foregroundStyle(.secondary) }
                if model.reminders.contains(warning.editorId) {
                    HStack {
                        Text("Reminder set").foregroundStyle(.secondary)
                        Button("Cancel") { model.cancelReminder(warning.editorId) }
                            .accessibilityLabel("Cancel the reminder")
                    }
                } else {
                    Button("Remind me at home") { model.remindAtHome(warning.editorId) }
                }
                if let error = model.reminderError { Text(error).foregroundStyle(.red) }
            }
            .font(.callout)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// Only while the user overrides the route: a reminder, and the way back.
struct SshRouteOverride: View {
    let host: HostSettings
    @Environment(AppModel.self) private var model

    var body: some View {
        if let route = sshRouteOverride(host: host) {
            HStack {
                Text("SSH route: \(route.label)").foregroundStyle(.secondary)
                Spacer()
                Button("Back to automatic") { model.setSshRoute(nil, of: host.id) }
                    .accessibilityLabel("SSH route of \(host.name) back to automatic")
            }
            .font(.callout)
            if let error = model.routeErrors[host.id] { Text(error).font(.callout).foregroundStyle(.red) }
        }
    }
}

/// Which address quick actions use, and the vitals of a host without a host agent. It does not change how
/// the Mac reaches the host.
struct SshRouteSection: View {
    let host: HostSettings
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("SSH route")
                Spacer()
                Picker("SSH route", selection: Binding { host.sshRoute } set: { model.setSshRoute($0, of: host.id) }) {
                    Text("Automatic").tag(SshRoute?.none)
                    ForEach([SshRoute.mesh, .outside], id: \.self) { Text($0.label).tag(Optional($0)) }
                }
                .labelsHidden()
                .fixedSize()
            }
            VStack(alignment: .leading) {
                Text(address).foregroundStyle(.secondary)
                if let error = model.routeErrors[host.id] { Text(error).foregroundStyle(.red) }
            }
            .font(.callout)
            .textSelection(.enabled)
        }
        .panel()
    }

    private var address: String {
        let status = model.shownStatus(of: host.id)
        guard let route = activeSshRoute(host: host, path: status?.path) else {
            return status == nil ? "Checking the host…" : "No address while the host does not answer."
        }
        do {
            let users = readsOverSsh(host: host) ? "Quick actions and vitals" : "Quick actions"
            return "\(users) use \(try sshAddress(host: host, route: route))"
        } catch {
            return message(of: error)
        }
    }
}

/// What the menu-bar icon opens.
struct PanelView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow
    @Environment(\.controlActiveState) private var activeState
    /// Its own window. Unlike a menu, it does not close by itself after a click.
    @State private var panelWindow: NSWindow?
    @State private var contentHeight: CGFloat = 0
    @State private var commandsHeight: CGFloat = 0
    @State private var hostsHeight: CGFloat = 0
    /// Waits for the answer to its question.
    @State private var asked: AskedAction?

    /// What the panel reads again when it changes.
    private struct PanelReadKey: Equatable {
        let isOpen: Bool
        let hosts: [HostSettings]
        let routes: [SshRoute?]
    }

    /// Its views can stay while it is closed, so this asks its window.
    private var isOpen: Bool { activeState == .key }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            // Without a Dock icon the app is not active, and its windows would open behind others.
            VStack(spacing: 0) {
                PanelCommand(title: "Open Pilotlight", symbol: "macwindow", key: "o") { open(MainView.windowID) }
                PanelCommand(title: "Settings…", symbol: "gearshape", key: ",") { open(SettingsView.windowID) }
                PanelCommand(title: "Quit Pilotlight", symbol: "power", key: "q") { NSApp.terminate(nil) }
            }
            .padding(6)
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { commandsHeight = $0 }
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    if let error = model.loadError {
                        Label {
                            Text(error)
                        } icon: {
                            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.red)
                        }
                        .fixedSize(horizontal: false, vertical: true)
                    } else if model.settings.hosts.isEmpty {
                        Label("No hosts yet. Add one in Settings.", systemImage: "desktopcomputer")
                            .foregroundStyle(.secondary)
                    }
                    HStack(alignment: .top, spacing: 20) {
                        ForEach(columns, id: \.first?.id) { hosts in
                            VStack(alignment: .leading, spacing: 12) {
                                ForEach(hosts, id: \.id) { hostRows($0) }
                            }
                            .frame(maxWidth: .infinity, alignment: .topLeading)
                        }
                    }
                    if !model.warnings.isEmpty {
                        Divider()
                        UpdateWarnings()
                    }
                }
                .buttonStyle(.borderless)
                .padding(12)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { hostsHeight = $0 }
            }
            .scrollBounceBehavior(.basedOnSize)
            .frame(height: min(hostsHeight, mostHostsHeight))
        }
        .frame(width: columns.count > 1 ? 680 : 340)
        // Its own height, not the one that the window offers.
        .fixedSize(horizontal: false, vertical: true)
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
        .background(WindowReader { panelWindow = $0 })
        .onChange(of: contentHeight) { fitWindow() }
        .onChange(of: panelWindow) { fitWindow() }
        .onChange(of: isOpen, initial: true) {
            model.panelIsOpen = isOpen
            if isOpen { fitWindow() }
            if !isOpen { asked = nil }
        }
        // Over SSH only while the panel is open: each time it opens, when a route changes, and then again.
        .task(id: readKey) {
            guard readKey.isOpen else { return }
            for host in model.settings.hosts where host.sshName != nil && model.runningActions[host.id] == nil {
                Task { await model.refreshActions(of: host) }
            }
            await model.readActionsAgain(
                of: { model.settings.hosts },
                isVisible: { true },
                isAsking: { asked?.hostId == $0 }
            )
        }
    }

    /// With several hosts always two, however busy they are, so that the panel keeps its shape: left, right,
    /// left, in the order of Settings.
    private var columns: [[HostSettings]] {
        let hosts = Array(model.settings.hosts.enumerated())
        guard hosts.count > 1 else { return [model.settings.hosts] }
        return [0, 1].map { side in hosts.filter { $0.offset % 2 == side }.map(\.element) }
    }

    /// What the screen has left below the commands. The hosts scroll in it.
    private var mostHostsHeight: CGFloat {
        let screen = (panelWindow?.screen ?? NSScreen.main)?.visibleFrame.height ?? 800
        return max(screen - commandsHeight - 24, 200)
    }

    private func hostRows(_ host: HostSettings) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HostRow(host: host, status: model.statuses[host.id])
            Group {
                SshRouteOverride(host: host)
                if model.wakes[host.id] != nil { WakeView(host: host) }
                PanelActions(host: host, asked: $asked) { tab in
                    UserDefaults.standard.set(tab.rawValue, forKey: HostTab.key)
                    model.shownHost = host.id
                    open(MainView.windowID)
                }
            }
            .padding(.leading, 28)
        }
    }

    private var readKey: PanelReadKey {
        let hosts = model.settings.hosts
        return PanelReadKey(isOpen: isOpen, hosts: hosts, routes: hosts.map { model.actionRoute(of: $0) })
    }

    /// The window of a `MenuBarExtra` can keep its old height when its content changes.
    /// Its top edge stays where it is, under the menu bar.
    private func fitWindow() {
        // After SwiftUI's own layout, which may already have resized the window.
        DispatchQueue.main.async {
            guard contentHeight > 0, let window = panelWindow, let view = window.contentView else { return }
            let insets = view.safeAreaInsets
            let change = contentHeight + insets.top + insets.bottom - view.frame.height
            guard abs(change) >= 1 else { return }
            var frame = window.frame
            frame.origin.y -= change
            frame.size.height += change
            window.setFrame(frame, display: true)
        }
    }

    /// The panel closes first, as a menu would.
    private func open(_ id: String) {
        // Before the other window takes the focus: then the panel is still the key window.
        (panelWindow ?? NSApp.keyWindow)?.close()
        NSApp.activate(ignoringOtherApps: true)
        openWindow(id: id)
    }
}

/// Tells which window a view is in, each time it moves into one. SwiftUI can build the view before
/// the panel has a window, and need not update it afterwards.
private struct WindowReader: NSViewRepresentable {
    let found: (NSWindow?) -> Void

    func makeNSView(context: Context) -> NSView {
        let view = Reporter()
        view.found = found
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {
        (view as? Reporter)?.found = found
    }

    private final class Reporter: NSView {
        var found: ((NSWindow?) -> Void)?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            let window = self.window
            // Not during the move itself: SwiftUI must not change its state then.
            DispatchQueue.main.async { [found] in found?(window) }
        }
    }
}

/// A row like those of a menu, with its keyboard shortcut.
private struct PanelCommand: View {
    let title: String
    let symbol: String
    let key: Character
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack {
                Label(title, systemImage: symbol)
                Spacer()
                Text("⌘\(String(key).uppercased())").foregroundStyle(.secondary).accessibilityHidden(true)
            }
        }
        .buttonStyle(PanelRowStyle())
        .keyboardShortcut(KeyEquivalent(key), modifiers: .command)
    }
}

/// Highlighted under the pointer, as in a menu, but quieter.
private struct PanelRowStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        PanelRow(configuration: configuration)
    }

    private struct PanelRow: View {
        let configuration: ButtonStyleConfiguration
        @State private var isHovered = false
        @Environment(\.isEnabled) private var isEnabled

        var body: some View {
            configuration.label
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    RoundedRectangle(cornerRadius: 5)
                        .fill(isHovered && isEnabled ? AnyShapeStyle(.quaternary) : AnyShapeStyle(.clear))
                )
                .contentShape(Rectangle())
                .opacity(configuration.isPressed ? 0.7 : 1)
                .onHover { isHovered = $0 }
        }
    }
}

/// How the Mac reaches the host, and what can be done about it.
struct HostHeader: View {
    let host: HostSettings
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        let status = model.shownStatus(of: host.id)
        let isChecking = model.statuses[host.id] == nil
        let answers = status?.path.answers == true
        VStack(alignment: .leading, spacing: 16) {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: status.symbol)
                    .font(.title2)
                    .foregroundStyle(answers && !isChecking ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary))
                    .frame(width: 44, height: 44)
                    .background(.quinary, in: Circle())
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    Text(status.label).font(.title2.weight(.semibold)).accessibilityAddTraits(.isHeader)
                    if let status {
                        // The page keeps the last state meanwhile, so this says that it may be old.
                        Text(isChecking ? "Checking again…" : status.explanation).foregroundStyle(.secondary)
                    }
                }
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                Button {
                    model.settingsHost = host.id
                    openWindow(id: SettingsView.windowID)
                } label: {
                    Label("Settings", systemImage: "gearshape")
                }
                .controlSize(.large)
                .help("Open Pilotlight's settings")
                // Only the button: the progress and the result need the whole width.
                if model.wakes[host.id] == nil {
                    WakeView(host: host).buttonStyle(.borderedProminent).controlSize(.large)
                }
            }
            if model.wakes[host.id] != nil {
                VStack(alignment: .leading, spacing: 8) { WakeView(host: host) }.panel()
            }
        }
    }
}

/// What a connection to the host needs: its agent, or that it is read over SSH, and the VS Code Server.
struct HostFacts: View {
    let host: HostSettings
    @Environment(AppModel.self) private var model

    var body: some View {
        // While the host does not answer, its agent cannot either.
        let answers = model.shownStatus(of: host.id)?.path.answers == true
        let agent = answers ? model.shownAgent(of: host.id) : nil
        let servers = model.vsCodeLines(for: host)
        let isOverSsh = readsOverSsh(host: host)
        if agent != nil || isOverSsh || !servers.isEmpty {
            VStack(alignment: .leading, spacing: 10) {
                if let agent {
                    FactRow(
                        symbol: "antenna.radiowaves.left.and.right", label: "Host agent", text: agent.text,
                        mark: agent.isConnected ? .good : .problem)
                }
                if isOverSsh {
                    let problem = answers ? model.shownSshRead(of: host.id)?.problem : nil
                    FactRow(
                        symbol: "antenna.radiowaves.left.and.right", label: "No host agent",
                        text: "The vitals and the server check come over SSH. “Asleep” needs the host agent: "
                            + "without it, a sleeping host shows as “Unreachable”."
                            + (problem.map { " The last read failed: \($0)" } ?? ""),
                        mark: problem == nil ? nil : .problem)
                }
                ForEach(servers, id: \.label) { line in
                    FactRow(symbol: line.symbol, label: line.label, text: line.text, mark: line.mark)
                }
            }
            .panel()
        }
    }
}

/// One of them, and its state.
private struct FactRow: View {
    enum Mark { case good, download, problem, unknown }

    let symbol: String
    let label: String
    let text: String
    /// Nil = there is nothing to judge.
    let mark: Mark?

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: symbol).foregroundStyle(.secondary).frame(width: 20).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(label).fontWeight(.medium)
                Text(text).font(.callout).foregroundStyle(.secondary)
            }
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            // The text says the same.
            markImage.accessibilityHidden(true)
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private var markImage: some View {
        switch mark {
        case .good: Image(systemName: "checkmark.circle.fill").foregroundStyle(Color.green)
        case .download: Image(systemName: "arrow.down.circle.fill").foregroundStyle(Color.accentColor)
        case .problem: Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Color.orange)
        case .unknown: Image(systemName: "questionmark.circle").foregroundStyle(Color.secondary)
        case nil: EmptyView()
        }
    }
}

extension ServerLine {
    /// Only decoration. With two editors, the name of the editor comes first.
    fileprivate var symbol: String {
        if label.hasSuffix("Remote SSH") { return "terminal" }
        if label.hasSuffix("Dev Containers") { return "shippingbox" }
        return "chevron.left.forwardslash.chevron.right"
    }

    fileprivate var mark: FactRow.Mark {
        switch state {
        case .ready: .good
        case .willDownload: .download
        case .unknown: .unknown
        }
    }
}

extension View {
    /// The surface of one group on the host page. In a `TileGrid`, it fills its tile.
    func panel() -> some View {
        padding(12)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(.quinary, in: RoundedRectangle(cornerRadius: 10))
    }
}

/// The name of a vitals or quick actions section.
struct SectionTitle: View {
    let title: String

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: symbol).foregroundStyle(.secondary).frame(width: 20).accessibilityHidden(true)
            Text(title).fontWeight(.medium)
        }
    }

    /// Only decoration: a section that is new to the app gets the last one.
    private var symbol: String {
        switch title {
        case "CPU": "cpu"
        case "Memory": "memorychip"
        case "GPU": "cube"
        case "Temperature": "thermometer.medium"
        case "Disk": "internaldrive"
        case "Network": "network"
        case "Coding agent sessions": ItemKind.codingAgent.symbol
        case "Containers": "shippingbox"
        case "Tasks": "hammer"
        case "Dev servers": "server.rack"
        case "Notebooks": "book"
        case "Uptime": "clock"
        default: "gauge.medium"
        }
    }
}

/// Tiles in as few rows as fit, spread evenly: four tiles are 4 or 2 + 2, never 3 + 1. The tiles of a
/// row have the same height and fill its width.
struct TileGrid: Layout {
    var minWidth: CGFloat = 200
    var spacing: CGFloat = 12

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = min(proposal.width ?? minWidth, 10_000)
        let rows = self.rows(subviews, width: width)
        let height = rows.reduce(0) { $0 + $1.height } + spacing * CGFloat(max(rows.count - 1, 0))
        return CGSize(width: width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for row in rows(subviews, width: bounds.width) {
            var x = bounds.minX
            for tile in row.tiles {
                tile.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(width: row.tileWidth, height: row.height))
                x += row.tileWidth + spacing
            }
            y += row.height + spacing
        }
    }

    private struct Row {
        let tiles: ArraySlice<LayoutSubview>
        let tileWidth: CGFloat
        let height: CGFloat
    }

    private func rows(_ subviews: Subviews, width: CGFloat) -> [Row] {
        guard !subviews.isEmpty else { return [] }
        let all = Array(subviews)
        let fitting = max(Int((width + spacing) / (minWidth + spacing)), 1)
        let rowCount = (all.count + fitting - 1) / fitting
        let columns = (all.count + rowCount - 1) / rowCount
        return stride(from: 0, to: all.count, by: columns).map { start in
            let tiles = all[start..<min(start + columns, all.count)]
            let tileWidth = max((width - spacing * CGFloat(tiles.count - 1)) / CGFloat(tiles.count), 0)
            let heights = tiles.map { $0.sizeThatFits(ProposedViewSize(width: tileWidth, height: nil)).height }
            return Row(tiles: tiles, tileWidth: tileWidth, height: heights.max() ?? 0)
        }
    }
}

/// The vitals: a tile for each section with a graph or a meter, and one panel for the
/// others.
struct VitalsView: View {
    let summaries: [VitalsSummary]
    let graphs: [VitalsGraph]

    var body: some View {
        let tiles = summaries.filter(hasTile)
        let others = summaries.filter { !hasTile($0) }
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Vitals").font(.headline).accessibilityAddTraits(.isHeader)
                if !graphs.isEmpty { Text("Last 10 minutes").font(.callout).foregroundStyle(.secondary) }
            }
            if summaries.isEmpty {
                Text("Update the host agent to see vitals").foregroundStyle(.secondary).panel()
            }
            if !tiles.isEmpty {
                TileGrid(minWidth: 320) {
                    ForEach(tiles, id: \.title) { summary in
                        VitalsTile(summary: summary, graphs: graphs.filter { $0.section == summary.title })
                    }
                }
            }
            if !others.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(others, id: \.title) { summary in
                        if summary.title != others.first?.title { Divider() }
                        row(summary)
                    }
                }
                .textSelection(.enabled)
                .panel()
            }
        }
    }

    private func hasTile(_ summary: VitalsSummary) -> Bool {
        summary.lines.contains { $0.share != nil } || graphs.contains { $0.section == summary.title }
    }

    @ViewBuilder
    private func row(_ summary: VitalsSummary) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 16) {
            SectionTitle(title: summary.title)
            Spacer(minLength: 0)
            VStack(alignment: .trailing, spacing: 6) {
                if let reason = summary.unavailable {
                    Text("Not available: \(reason)").foregroundStyle(.secondary)
                }
                ForEach(summary.lines, id: \.label) { line in
                    HStack(spacing: 8) {
                        if !line.label.isEmpty { Text(line.label).foregroundStyle(.secondary) }
                        Text(line.text).monospacedDigit()
                    }
                    .accessibilityElement(children: .combine)
                }
            }
            .multilineTextAlignment(.trailing)
        }
        if !summary.details.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(summary.details, id: \.label) { VitalsRow(reading: $0) }
            }
            .font(.callout)
            .padding(.leading, 26)
        }
    }
}

extension VitalsReading {
    fileprivate var percents: [Double]? {
        if case .percents(let all) = value { all } else { nil }
    }
}

/// One section, with all its values.
struct VitalsTile: View {
    let summary: VitalsSummary
    let graphs: [VitalsGraph]

    var body: some View {
        let bars = summary.details.filter { $0.percents != nil }
        let others = summary.details.filter { $0.percents == nil }
        VStack(alignment: .leading, spacing: 10) {
            SectionTitle(title: summary.title)
            ForEach(summary.lines, id: \.label) { line in
                // Lines with a label, such as two disks, are equally important.
                VitalsLineView(
                    line: line, graph: graphs.first { $0.line == line.label },
                    leads: line.label.isEmpty || summary.lines.count == 1, graphHeight: 84)
            }
            ForEach(bars, id: \.label) { VitalsRow(reading: $0) }
            if !others.isEmpty {
                Divider()
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(others, id: \.label) { VitalsRow(reading: $0) }
                }
                .font(.callout)
            }
        }
        .textSelection(.enabled)
        .panel()
    }
}

/// Points down while the rows below it are shown.
struct FoldMark: View {
    let isOpen: Bool

    var body: some View {
        Image(systemName: "chevron.right")
            .font(.caption.weight(.semibold))
            .foregroundStyle(.secondary)
            .rotationEffect(.degrees(isOpen ? 90 : 0))
            .accessibilityHidden(true)
    }
}

/// The value, with its graph or its meter below.
struct VitalsLineView: View {
    let line: VitalsLine
    let graph: VitalsGraph?
    /// It is the main value of its tile.
    let leads: Bool
    let graphHeight: CGFloat
    var showsScale = true

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            if leads {
                VStack(alignment: .leading, spacing: 2) {
                    VitalsLineValue(line: line).font(.title3.weight(.semibold))
                    if !line.label.isEmpty { Text(line.label).font(.callout).foregroundStyle(.secondary) }
                }
            } else {
                // Always one line. The value changes at each reading, such as the speed of a network, so a
                // layout chosen by its length would move the graph up and down.
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(line.label)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help(line.label)
                    Spacer(minLength: 0)
                    VitalsLineValue(line: line)
                        .lineLimit(1)
                        .minimumScaleFactor(0.75)
                        .layoutPriority(1)
                }
                .font(.callout)
            }
            VitalsLineChart(line: line, graph: graph, graphHeight: graphHeight, showsScale: showsScale)
        }
        .accessibilityElement(children: .combine)
    }
}

/// Its graph, or its meter if it changes too slowly for one.
struct VitalsLineChart: View {
    let line: VitalsLine
    let graph: VitalsGraph?
    let graphHeight: CGFloat
    let showsScale: Bool

    var body: some View {
        if let graph {
            GraphView(graph: graph, isAlmostFull: line.isAlmostFull, height: graphHeight, showsScale: showsScale)
        } else if let share = line.share {
            Meter(share: share, isAlmostFull: line.isAlmostFull)
        }
    }
}

struct VitalsLineValue: View {
    let line: VitalsLine

    var body: some View {
        HStack(spacing: 6) {
            if line.isAlmostFull {
                Image(systemName: "exclamationmark.triangle.fill")
                    .foregroundStyle(.orange)
                    .help("Almost full")
                    .accessibilityLabel("Almost full")
            }
            Text(line.text).monospacedDigit()
        }
    }
}

/// Beside each other, or below each other if the tile is too narrow.
struct LabelAndValue<Value: View>: View {
    let label: String
    @ViewBuilder let value: Value

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(label).foregroundStyle(.secondary)
                Spacer(minLength: 0)
                value
            }
            VStack(alignment: .leading, spacing: 1) {
                Text(label).foregroundStyle(.secondary)
                value
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// The last 10 minutes, with now at the right edge. The text above it says the current value.
struct GraphView: View {
    let graph: VitalsGraph
    let isAlmostFull: Bool
    let height: CGFloat
    let showsScale: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Chart {
                ForEach(graph.series, id: \.label) { series in
                    let lineColor = color(of: series)
                    ForEach(series.points, id: \.seconds) { point in
                        // Two areas would be stacked on each other.
                        if graph.series.count == 1 {
                            AreaMark(x: .value("Seconds", point.seconds), y: .value(series.label, point.value))
                                .foregroundStyle(lineColor.opacity(0.2))
                        }
                        LineMark(
                            x: .value("Seconds", point.seconds), y: .value("Value", point.value),
                            series: .value("Series", series.label)
                        )
                        .foregroundStyle(lineColor)
                        .lineStyle(StrokeStyle(lineWidth: 1.5, lineJoin: .round))
                    }
                }
            }
            .chartXScale(domain: -600.0...0.0)
            .chartYScale(domain: 0.0...graph.top)
            .chartXAxis(.hidden)
            .chartYAxis {
                AxisMarks(values: [0, graph.top / 2, graph.top]) { _ in AxisGridLine() }
            }
            .chartLegend(.hidden)
            .frame(height: height)
            if showsScale { scale }
        }
        .accessibilityHidden(true)
    }

    private var scale: some View {
        HStack(spacing: 10) {
            if graph.series.count > 1 {
                ForEach(graph.series, id: \.label) { series in
                    HStack(spacing: 4) {
                        Capsule().fill(color(of: series)).frame(width: 10, height: 3)
                        Text(series.label)
                    }
                }
            }
            Spacer(minLength: 0)
            Text("0 to \(graph.topText)").monospacedDigit()
        }
        .font(.caption)
        .foregroundStyle(.secondary)
    }

    private func color(of series: GraphSeries) -> Color {
        if isAlmostFull { return .orange }
        return series.label == graph.series.first?.label ? .accentColor : .purple
    }
}

/// `share`: from 0 to 1. The text above it says the same.
struct Meter: View {
    let share: Double
    let isAlmostFull: Bool
    private let height: CGFloat = 6

    var body: some View {
        GeometryReader { space in
            ZStack(alignment: .leading) {
                Capsule().fill(.quaternary)
                if share > 0 {
                    Capsule()
                        .fill(isAlmostFull ? AnyShapeStyle(.orange) : AnyShapeStyle(.tint))
                        .frame(width: max(space.size.width * CGFloat(min(share, 1)), height))
                }
            }
        }
        .frame(height: height)
        .accessibilityHidden(true)
    }
}

struct VitalsRow: View {
    let reading: VitalsReading

    var body: some View {
        if let all = reading.percents {
            VStack(alignment: .leading, spacing: 4) {
                Text(reading.label).font(.callout).foregroundStyle(.secondary)
                Bars(percents: all)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(reading.label)
            .accessibilityValue(vitalsText(value: reading.value) ?? "")
        } else if let text = vitalsText(value: reading.value) {
            LabelAndValue(label: reading.label) { Text(text).monospacedDigit() }
                .accessibilityElement(children: .combine)
        }
    }
}

/// One small bar for each value, from 0 to 100 percent.
struct Bars: View {
    let percents: [Double]
    private let height = 24.0

    var body: some View {
        // Also the cores of a very large host must fit into a tile.
        HStack(spacing: percents.count > 64 ? 0 : percents.count > 32 ? 1 : 2) {
            ForEach(percents.indices, id: \.self) { i in
                ZStack(alignment: .bottom) {
                    Rectangle().fill(.quaternary)
                    Rectangle().fill(.tint).frame(height: height * min(max(percents[i] / 100, 0), 1))
                }
                .frame(minWidth: 1, maxWidth: .infinity)
            }
        }
        .frame(height: height)
    }
}

/// An action that waits for the answer to its question. It keeps its host: the user can select another.
struct AskedAction {
    let action: QuickAction
    let hostId: String
}

/// The shape differs too, not only the colour. The text beside it says the same.
struct ToneMark: View {
    let tone: QuickActionTone

    var body: some View {
        switch tone {
        case .waiting: mark("exclamationmark.circle.fill", .orange, size: 13)
        case .working: mark("circle.fill", .green, size: 8)
        case .failed: mark("xmark.circle.fill", .red, size: 13)
        case .quiet: mark("circle", .secondary, size: 8)
        }
    }

    private func mark(_ symbol: String, _ color: Color, size: CGFloat) -> some View {
        Image(systemName: symbol).font(.system(size: size)).foregroundStyle(color).accessibilityHidden(true)
    }
}

extension ItemKind {
    var symbol: String {
        switch self {
        case .codingAgent: "sparkle"
        case .task: "hammer"
        case .devServer: "globe"
        case .notebookServer: "book"
        case .container: "shippingbox"
        case .devContainer: "curlybraces.square"
        }
    }

    /// For VoiceOver and the pointer.
    var name: String {
        switch self {
        case .codingAgent: "Coding agent"
        case .task: "Task"
        case .devServer: "Dev server"
        case .notebookServer: "Notebook server"
        case .container: "Container"
        case .devContainer: "Dev container"
        }
    }
}

/// The type of an item, with its state as a small badge. The text beside it says the state too.
struct KindMark: View {
    let kind: ItemKind
    let tone: QuickActionTone

    var body: some View {
        Image(systemName: kind.symbol)
            .font(.system(size: 14))
            .foregroundStyle(.secondary)
            .frame(width: 20, height: 18)
            .overlay(alignment: .bottomTrailing) {
                if tone != .quiet {
                    // The ring keeps it apart from the icon.
                    ToneMark(tone: tone)
                        .scaleEffect(0.75)
                        .frame(width: 9, height: 9)
                        .background(Circle().fill(.background).padding(-1))
                        .offset(x: 3, y: 2)
                }
            }
            .help(kind.name)
            .accessibilityLabel(kind.name)
    }
}

/// What the user can do on the host over SSH. It does not know what the actions are about.
struct QuickActionsView: View {
    let host: HostSettings
    let tab: HostTab
    @Binding var asked: AskedAction?
    /// Groups that show all their items.
    @Binding var openGroups: Set<String>
    @Binding var showsInactive: Bool
    /// What the user had used when the overview opened: its projects keep that order.
    @State private var order: [UsedItem] = []
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow

    /// The checkouts are read again when one of these changes.
    private struct CheckoutRead: Equatable {
        let host: String
        let tab: HostTab
        let isShown: Bool
        let actionsReadAt: Date?
    }

    /// The window often comes to the front only after the quick actions were read, such as from the panel.
    private var checkoutRead: CheckoutRead {
        CheckoutRead(
            host: host.id, tab: tab, isShown: model.mainWindowInFront,
            actionsReadAt: model.actionsReadAt[host.id])
    }

    /// The project of each item that this tab shows.
    private var shownProjects: [Project] {
        if tab == .overview {
            let rows = model.overview(of: host, order: order)?.groups.flatMap(\.rows) ?? []
            return rows.flatMap(\.items).compactMap(\.project)
        }
        return (model.quickActions[host.id] ?? []).flatMap { section -> [Project] in
            guard tab.lists(section.title), case .items(let items) = section.content else { return [] }
            return items.compactMap(\.project)
        }
    }

    private var isBusy: Bool { model.runningActions[host.id] != nil || model.actionReads[host.id] != nil }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            header
            if let ended = model.actionResults[host.id], let problem = ended.problem {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    // Red only for the mark: red text is hard to read.
                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.red).accessibilityHidden(true)
                    Text(problem)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    Button("OK") { model.dismissActionResult(host.id) }
                }
                .accessibilityElement(children: .contain)
                .panel()
            }
            if let sections = model.quickActions[host.id] {
                if tab == .overview, let shown = model.overview(of: host, order: order) {
                    overview(shown)
                } else {
                    let listed = sections.filter { tab.lists($0.title) }
                    // One section alone is what the tab is called.
                    ForEach(listed, id: \.title) { panel(for: $0, showsTitle: listed.count > 1) }
                }
            } else {
                HStack(spacing: 8) {
                    if isReading { ProgressView().controlSize(.small) }
                    Text(missing).foregroundStyle(.secondary)
                }
                .panel()
            }
        }
        .onAppear { opened() }
        .onChange(of: host.id) { opened() }
        .onChange(of: tab) { opened() }
        .task(id: checkoutRead) {
            if checkoutRead.isShown { await model.refreshCheckouts(of: host, projects: shownProjects) }
        }
    }

    private func opened() {
        order = model.usedItems(on: host.id)
        model.tryLargeCheckouts(on: host.id)
    }

    private var header: some View {
        HStack {
            Text(tab.fullTitle).font(.headline).accessibilityAddTraits(.isHeader)
            Spacer()
            Group {
                if let action = model.runningActions[host.id] {
                    Text("\(action.label): \(action.title)…")
                } else if let read = model.actionsReadAt[host.id] {
                    Text("Read at \(read.formatted(date: .omitted, time: .shortened))")
                }
            }
            .font(.callout)
            .foregroundStyle(.secondary)
            Button {
                model.tryLargeCheckouts(on: host.id)
                Task { await model.refreshActions(of: host) }
            } label: {
                // Both keep their place, so that the header does not move.
                ZStack {
                    Image(systemName: "arrow.clockwise").opacity(isBusy ? 0 : 1)
                    if isBusy { ProgressView().controlSize(.small) }
                }
            }
            .buttonStyle(.borderless)
            .disabled(isBusy || model.actionRoute(of: host) == nil)
            .keyboardShortcut("r")
            .help("Refresh (⌘R)")
            .accessibilityLabel("Refresh the quick actions")
        }
    }

    /// By project: the core decides what shows, and in what order.
    @ViewBuilder
    private func overview(_ shown: Overview) -> some View {
        if let reason = shown.unavailable {
            Text("Not available: \(reason)").foregroundStyle(.secondary).textSelection(.enabled).panel()
        } else if shown.groups.isEmpty {
            Text("Nothing is running on this host.").foregroundStyle(.secondary).panel()
        }
        ForEach(shown.groups, id: \.folder) { group in
            Text(group.name)
                .font(.headline)
                .help(group.folder ?? "In no project")
                .accessibilityAddTraits(.isHeader)
                .padding(.top, 4)
            projectRows(group).panel()
        }
        if host.projectFolders.isEmpty {
            HStack {
                Text("Add a project folder to see tasks, dev servers and notebooks")
                    .fixedSize(horizontal: false, vertical: true)
                Spacer()
                Button("Settings…") {
                    model.settingsHost = host.id
                    openWindow(id: SettingsView.windowID)
                }
            }
            .font(.callout)
            .foregroundStyle(.secondary)
        }
    }

    /// The one that the item is in. Nil also until it is read.
    private func checkout(of item: QuickActionItem) -> Checkout? {
        guard let project = item.project else { return nil }
        let folder = project.worktreeFolder ?? project.folder
        return model.checkouts[host.id]?.first { $0.folder == folder }
    }

    /// The one that all of them are in, so that the line above them can show it once.
    private func sharedCheckout(of items: [QuickActionItem]) -> Checkout? {
        guard let first = items.first.flatMap(checkout(of:)),
            items.allSatisfy({ checkout(of: $0)?.folder == first.folder })
        else { return nil }
        return first
    }

    /// Below the name of what is in it, in the same column. `id`: of that.
    private func changes(_ checkout: Checkout, id: String, showsWorktree: Bool = true) -> some View {
        let foldId = "changes/\(id)"
        return CheckoutView(
            checkout: checkout, showsWorktree: showsWorktree, isOpen: openGroups.contains(foldId)
        ) {
            openGroups.formSymmetricDifference([foldId])
        }
        .padding(.leading, 28)
    }

    private func projectRows(_ group: ProjectGroup) -> some View {
        let items = group.rows.flatMap(\.items)
        let slots = Self.slots(for: items)
        return VStack(alignment: .leading, spacing: 12) {
            ForEach(group.rows, id: \.id) { shown in
                switch shown {
                case .item(let shown): row(shown.item, in: shown.section, slots: slots, isAlone: true)
                case .stack(let name, let items):
                    stack(name, items, foldId: "overview/\(group.folder ?? "")/\(name)", slots: slots)
                }
            }
        }
    }

    /// One line for a Compose stack. Its containers show below it only while it is open.
    @ViewBuilder
    private func stack(_ name: String, _ items: [ShownItem], foldId: String, slots: [String]) -> some View {
        let isOpen = openGroups.contains(foldId)
        let active = items.filter(\.item.isActive).count
        let shared = sharedCheckout(of: items.map(\.item))
        VStack(alignment: .leading, spacing: 6) {
            Button { openGroups.formSymmetricDifference([foldId]) } label: {
                HStack(spacing: 8) {
                    Image(systemName: "square.3.layers.3d")
                        .foregroundStyle(.secondary)
                        .frame(width: 20)
                        .accessibilityLabel("Compose stack")
                    Text(name)
                    Text("\(active) of \(items.count) running").foregroundStyle(.secondary).monospacedDigit()
                    FoldMark(isOpen: isOpen)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(isOpen ? "Shown" : "Hidden")
            if let shared { changes(shared, id: foldId, showsWorktree: false) }
        }
        if isOpen {
            ForEach(items, id: \.item.id) { shown in
                row(shown.item, in: shown.section, slots: slots, isAlone: true, showsChanges: shared == nil)
                    .padding(.leading, 28)
            }
        }
    }

    private func panel(for section: QuickActionSection, showsTitle: Bool) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            switch section.content {
            case .unavailable(let reason):
                if showsTitle { SectionTitle(title: section.title) }
                Text("Not available: \(reason)").foregroundStyle(.secondary).textSelection(.enabled)
            case .items(let items):
                let active = items.filter(\.isActive).count
                let waiting = items.filter { $0.tone == .waiting }.count
                let slots = Self.slots(for: items)
                // Alone in its tab, the tab says all this.
                if showsTitle {
                    HStack(spacing: 12) {
                        SectionTitle(title: section.title)
                        Spacer()
                        if waiting > 0 {
                            HStack(spacing: 4) {
                                ToneMark(tone: .waiting)
                                Text("\(waiting) waiting")
                            }
                            .font(.callout.weight(.medium))
                        }
                        if active > 0 { Text("\(active) active").font(.callout).foregroundStyle(.secondary) }
                    }
                }
                rows(items.filter { $0.group == nil && $0.insideOf == nil }, of: items, in: section.title, slots: slots)
                groups(items, in: section, slots: slots)
            }
        }
        .panel()
    }

    /// The first read: no list yet, but the host answers.
    private var isReading: Bool { model.statuses[host.id] != nil && model.actionRoute(of: host) != nil }

    /// Why there is no list.
    private var missing: String {
        if model.statuses[host.id] == nil { return "Checking the host…" }
        if model.actionRoute(of: host) == nil { return "Not available while the host does not answer." }
        return "Reading over SSH…"
    }

    /// Many stopped containers would hide the running ones, so they are folded.
    @ViewBuilder
    private func rows(
        _ items: [QuickActionItem], of all: [QuickActionItem], in section: String, slots: [String]
    ) -> some View {
        let inactive = items.filter { !$0.isActive && !$0.actions.isEmpty }
        let others = items.filter { $0.isActive || $0.actions.isEmpty }
        let folds = inactive.count > 3 && others.contains { $0.isActive }
        ForEach(others, id: \.id) { branch($0, of: all, in: section, slots: slots) }
        if folds {
            Button { showsInactive.toggle() } label: {
                HStack(spacing: 8) {
                    FoldMark(isOpen: showsInactive).frame(width: 20)
                    Text("\(inactive.count) not running")
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .accessibilityValue(showsInactive ? "Shown" : "Hidden")
        }
        if !folds || showsInactive {
            ForEach(inactive, id: \.id) { branch($0, of: all, in: section, slots: slots) }
        }
    }

    /// An item, and right below it what runs inside it, such as the containers in a dev container. As in
    /// `rows`, many stopped ones are folded.
    @ViewBuilder
    private func branch(
        _ item: QuickActionItem, of all: [QuickActionItem], in section: String, slots: [String],
        showsChanges: Bool = true
    ) -> some View {
        let inner = all.filter { $0.insideOf == item.id }
        if inner.isEmpty {
            row(item, in: section, slots: slots, showsChanges: showsChanges)
        } else {
            let inactive = inner.filter { !$0.isActive && !$0.actions.isEmpty }
            let others = inner.filter { $0.isActive || $0.actions.isEmpty }
            let folds = inactive.count > 3 && others.contains { $0.isActive }
            let foldId = "inside/\(item.id)"
            let isOpen = openGroups.contains(foldId)
            let first = folds ? others : others + inactive
            let folded = folds && isOpen ? inactive : []
            let hasChanges = showsChanges && checkout(of: item) != nil
            VStack(alignment: .leading, spacing: 0) {
                row(item, in: section, slots: slots, showsChanges: showsChanges, isAboveTwig: true)
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(first, id: \.id) { one in
                        // Its changes are those of the item above.
                        row(one, in: section, slots: slots, showsChanges: false)
                            .twig(
                                isFirst: !hasChanges && one.id == first.first?.id,
                                isLast: !folds && one.id == first.last?.id)
                    }
                    if folds {
                        Button { openGroups.formSymmetricDifference([foldId]) } label: {
                            HStack(spacing: 8) {
                                FoldMark(isOpen: isOpen).frame(width: 20)
                                Text("\(inactive.count) not running")
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(.secondary)
                        .accessibilityValue(isOpen ? "Shown" : "Hidden")
                        .twig(isFirst: false, isLast: folded.isEmpty)
                    }
                    ForEach(folded, id: \.id) { one in
                        row(one, in: section, slots: slots, showsChanges: false)
                            .twig(isFirst: false, isLast: one.id == folded.last?.id)
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel("Inside \(item.label)")
            }
        }
    }

    /// One line for each group. While it is folded, only what runs shows below it.
    private func groups(
        _ items: [QuickActionItem], in section: QuickActionSection, slots: [String]
    ) -> some View {
        let names = items.compactMap(\.group).reduce(into: [String]()) { if !$0.contains($1) { $0.append($1) } }
        return ForEach(names.map { "group/\($0)" }, id: \.self) { id in
            let all = items.filter { $0.group.map { "group/\($0)" } == id }
            let isOpen = openGroups.contains(id)
            let active = all.filter(\.isActive)
            let hidesFailed = !isOpen && all.contains { !$0.isActive && $0.tone == .failed }
            // That line names a project or a stack. Only "Dev containers" has any project in it.
            let isOfOne = !all.contains { $0.kind == .devContainer }
            let shared = isOfOne ? sharedCheckout(of: all) : nil
            VStack(alignment: .leading, spacing: 6) {
                Button { openGroups.formSymmetricDifference([id]) } label: {
                    HStack(spacing: 8) {
                        FoldMark(isOpen: isOpen).frame(width: 20)
                        Text(all.first?.group ?? "").fontWeight(.medium)
                        Text("\(active.count) of \(all.count) running")
                            .foregroundStyle(.secondary)
                            .monospacedDigit()
                        // Folded, nothing else shows what does not run.
                        if hidesFailed { ToneMark(tone: .failed) }
                        // Its tasks run there, not on the host. Folded, its line is all that shows whether
                        // that runs.
                        if let place = all.first?.place {
                            PlaceMark(place: place, isRunning: !all.contains(where: \.startsPlace))
                                .padding(.leading, 4)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(hidesFailed ? "Something in it has a problem" : "")
                .accessibilityValue((isOpen ? "Shown" : "Hidden") + (hidesFailed ? ", with a problem" : ""))
                if let shared { changes(shared, id: "\(section.title)/\(id)") }
            }
            ForEach(isOpen ? all : active, id: \.id) {
                branch($0, of: items, in: section.title, slots: slots, showsChanges: shared == nil)
                    .padding(.leading, 28)
            }
        }
    }

    /// The icons that some of these rows have. Each gets a column, so that the buttons line up.
    private static func slots(for items: [QuickActionItem]) -> [String] {
        QuickAction.icons.filter { icon in
            items.contains { $0.actions.contains { $0.label == icon } }
        }
    }

    /// `isAlone`: in the overview, without its tab and group around it, so it says what these are.
    /// `isAboveTwig`: the line to what runs inside it starts at its mark.
    private func row(
        _ item: QuickActionItem, in section: String, slots: [String], isAlone: Bool = false,
        showsChanges: Bool = true, isAboveTwig: Bool = false
    ) -> some View {
        let running = model.runningActions[host.id].flatMap { $0.item == item.id ? $0 : nil }
        let isBelowOther = item.group != nil || item.insideOf != nil
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Group {
                    if running == nil {
                        if isAlone, let kind = item.kind {
                            KindMark(kind: kind, tone: item.tone)
                        } else {
                            ToneMark(tone: item.tone)
                        }
                    } else {
                        ProgressView().controlSize(.small).accessibilityHidden(true)
                    }
                }
                .frame(width: 20)
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.label)
                        .foregroundStyle(isBelowOther && item.actions.isEmpty ? .secondary : .primary)
                    Group {
                        if let running {
                            Text("\(running.label)…")
                        } else {
                            subtitle(of: item, isAlone: isAlone)
                        }
                        // In a group or below its container, that line already says so.
                        if !isBelowOther || isAlone, let place = item.place { PlaceMark(place: place) }
                    }
                    .font(.callout)
                    // The question shows all of it, and so does the pointer.
                    if let command = item.command {
                        Text(command)
                            .font(.caption.monospaced())
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .help(command)
                    }
                }
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 8)
                if !item.actions.isEmpty { buttons(of: item, slots: slots) }
            }
            if showsChanges, let found = checkout(of: item) {
                // The overview says the worktree in the details.
                changes(found, id: "\(section)/\(item.id)", showsWorktree: !isAlone)
                    .background(alignment: .leading) {
                        if isAboveTwig {
                            // In the column of the twig, from the mark down to it.
                            Rectangle().fill(.tertiary).frame(width: 1).padding(.leading, 9.5).padding(.top, -14)
                                .accessibilityHidden(true)
                        }
                    }
            }
        }
    }

    private func subtitle(of item: QuickActionItem, isAlone: Bool) -> Text {
        let details = [item.detail, isAlone ? item.group ?? "" : ""].filter { !$0.isEmpty }.joined(separator: ", ")
        let state: Text = Text(item.state)
            .fontWeight(item.tone == .waiting || item.tone == .failed ? .medium : .regular)
            .foregroundStyle(item.tone == .quiet ? .secondary : .primary)
        if details.isEmpty { return state }
        if item.state.isEmpty { return Text(details).foregroundStyle(.secondary) }
        return Text("\(state)\(Text(" · " + details).foregroundStyle(.secondary))")
    }

    @ViewBuilder
    private func buttons(of item: QuickActionItem, slots: [String]) -> some View {
        // While the host is checked again, the last list stays, but nothing can run.
        let isOff = isBusy || model.actionRoute(of: host) == nil
        ForEach(item.actions.filter { $0.spot == .button }, id: \.label) { action in
            Button { perform(action) } label: {
                Group {
                    if let symbol = action.symbol {
                        Label(action.label, systemImage: symbol)
                    } else {
                        Text(action.label)
                    }
                }
                .frame(minWidth: 52, minHeight: 16)
            }
            .disabled(isOff)
            .help("\(action.label) \(action.title)")
            .accessibilityLabel("\(action.label) \(action.title)")
        }
        .fixedSize()
        ForEach(slots, id: \.self) { slot in
            if let action = item.actions.first(where: { $0.label == slot }) {
                Button { perform(action) } label: { icon(action.symbol) }
                    .disabled(isOff)
                    .help("\(action.label) \(action.title)")
                    .accessibilityLabel("\(action.label) \(action.title)")
            } else {
                // Keeps the column.
                Button {} label: { icon(nil) }.hidden().accessibilityHidden(true)
            }
        }
        menu(of: item, isOff: isOff)
    }

    private func icon(_ symbol: String?) -> some View {
        Image(systemName: symbol ?? "circle").frame(width: 16, height: 16)
    }

    private func menu(of item: QuickActionItem, isOff: Bool) -> some View {
        let actions = item.actions.filter { $0.spot == .menu }
        // Then it only keeps the column.
        let isEmpty = actions.isEmpty
        return Menu {
            ForEach(actions, id: \.label) { action in
                Button { perform(action) } label: { Label(action.label, systemImage: action.symbol ?? "circle") }
                    .disabled(isOff)
            }
        } label: {
            Image(systemName: "ellipsis").frame(width: 16, height: 16)
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("More for \(item.label)")
        .accessibilityLabel("More for \(item.label)")
        .opacity(isEmpty ? 0 : 1)
        .disabled(isEmpty)
        .accessibilityHidden(isEmpty)
    }

    private func perform(_ action: QuickAction) {
        if opensOnMac(action: action) {
            model.open(action, on: host.id)
        } else if action.question == nil {
            model.run(action, on: host.id)
        } else {
            asked = AskedAction(action: action, hostId: host.id)
        }
    }
}

/// The branch of a checkout and what is left to commit or push. A click unfolds the changed files.
struct CheckoutView: View {
    let checkout: Checkout
    let showsWorktree: Bool
    let isOpen: Bool
    let toggle: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if checkout.files.isEmpty {
                line
            } else {
                Button(action: toggle) { line.contentShape(Rectangle()) }
                    .buttonStyle(.plain)
                    .accessibilityValue(isOpen ? "Shown" : "Hidden")
                    .accessibilityHint("Shows the changed files")
                if isOpen { files }
            }
        }
        .font(.callout)
    }

    /// Beside each other, or below the branch if that is too long.
    private var line: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) {
                branch
                state
            }
            VStack(alignment: .leading, spacing: 4) {
                branch
                state
            }
        }
    }

    /// The badge of `PlaceMark`, so that the eye finds the branches in a column.
    @ViewBuilder
    private var branch: some View {
        if let name = checkout.branch {
            HStack(spacing: 4) {
                Image(systemName: "arrow.triangle.branch")
                    .imageScale(.small)
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
                Text(name).lineLimit(1).truncationMode(.middle)
            }
            .padding(.horizontal, 6)
            .padding(.vertical, 1)
            .background(.quaternary, in: Capsule())
            .help(checkout.worktree.map { "\(name), in the worktree \($0)" } ?? name)
        }
    }

    private var state: some View {
        HStack(spacing: 8) {
            // The text beside it says the same.
            if checkout.hasConflicts {
                Image(systemName: "exclamationmark.triangle.fill")
                    .foregroundStyle(.orange)
                    .accessibilityHidden(true)
            }
            if showsWorktree, let worktree = checkout.worktree {
                Text("worktree \(worktree)").foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            }
            text(checkout.changes)
            if checkout.added > 0 || checkout.removed > 0 {
                LinesBar(added: checkout.added, removed: checkout.removed)
            }
            if !checkout.commits.isEmpty { text(checkout.commits).help(checkout.help ?? "") }
            if !checkout.files.isEmpty { FoldMark(isOpen: isOpen) }
        }
    }

    /// What is left to do stands out, so that a checkout with nothing to do is quiet.
    private func text(_ pieces: [LinePiece]) -> some View {
        pieces.reduce(Text(verbatim: "")) { text, piece in
            let next: Text = Text(verbatim: piece.text)
                .foregroundStyle(piece.standsOut ? .primary : .secondary)
            return Text("\(text)\(next)")
        }
        .monospacedDigit()
        .multilineTextAlignment(.leading)
        .fixedSize(horizontal: false, vertical: true)
    }

    private var files: some View {
        VStack(alignment: .leading, spacing: 5) {
            // Two files can show the same path.
            ForEach(Array(checkout.files.enumerated()), id: \.offset) { _, file in
                HStack(spacing: 8) {
                    Text(file.state)
                        .foregroundStyle(file.hasConflict ? .primary : .secondary)
                        .frame(width: 60, alignment: .leading)
                    path(of: file).lineLimit(1).truncationMode(.middle).textSelection(.enabled).help(file.path)
                    Spacer(minLength: 8)
                    if let lines = file.lines {
                        Text(lines).foregroundStyle(.secondary).monospacedDigit().fixedSize()
                    }
                    // Without lines, it only keeps the column.
                    LinesBar(added: file.added, removed: file.removed)
                }
                .accessibilityElement(children: .combine)
            }
            if checkout.moreFiles > 0 {
                // Below the paths.
                Text("and \(checkout.moreFiles) more").foregroundStyle(.secondary).padding(.leading, 68)
            }
        }
        .padding(.leading, 6)
        .padding(.bottom, 4)
        // In a wide window, the counts stay close to their paths.
        .frame(maxWidth: 560, alignment: .leading)
    }

    /// The name of the file stands out from its folders.
    private func path(of file: ChangedFile) -> Text {
        guard let slash = file.path.lastIndex(of: "/") else { return Text(verbatim: file.path) }
        let start = file.path.index(after: slash)
        let folders: Text = Text(verbatim: String(file.path[..<start])).foregroundStyle(.secondary)
        return Text("\(folders)\(Text(verbatim: String(file.path[start...])))")
    }
}

/// How much of a change is new lines, and how much removed ones. The text beside it has the numbers.
struct LinesBar: View {
    let added: UInt32
    let removed: UInt32
    private static let width: CGFloat = 28

    var body: some View {
        HStack(spacing: 1) {
            if added > 0 { Rectangle().fill(.green).frame(width: removed > 0 ? addedWidth : nil) }
            if removed > 0 { Rectangle().fill(.red) }
        }
        .frame(width: Self.width, height: 4)
        .clipShape(Capsule())
        .accessibilityHidden(true)
    }

    /// Of both, something always shows.
    private var addedWidth: CGFloat {
        let share = CGFloat(added) / (CGFloat(added) + CGFloat(removed))
        return Self.width * min(max(share, 0.15), 0.85)
    }
}

/// The line from an item down to one that runs inside it: from the column of its mark to the mark of the
/// row, and on to the next row if there is one.
private struct TwigLine: Shape {
    static let gap: CGFloat = 10
    let isFirst: Bool
    let isLast: Bool

    func path(in rect: CGRect) -> SwiftUI.Path {
        // The middle of the 20 points that a mark has in each row.
        let x = rect.minX + 10
        let y = rect.minY + Self.gap + (rect.height - Self.gap) / 2
        let radius: CGFloat = 6
        // The core has a `Path` too.
        var path = SwiftUI.Path()
        // The first one starts closer to the mark of the item above, which is in the middle of its row.
        path.move(to: CGPoint(x: x, y: rect.minY - (isFirst ? 8 : 0)))
        path.addLine(to: CGPoint(x: x, y: y - radius))
        path.addQuadCurve(to: CGPoint(x: x + radius, y: y), control: CGPoint(x: x, y: y))
        path.addLine(to: CGPoint(x: x + 20, y: y))
        if !isLast {
            path.move(to: CGPoint(x: x, y: y - radius))
            path.addLine(to: CGPoint(x: x, y: rect.maxY))
        }
        return path
    }
}

extension View {
    /// A row that belongs to the one above it, with the line between them.
    fileprivate func twig(isFirst: Bool, isLast: Bool) -> some View {
        padding(.leading, 28)
            .padding(.top, TwigLine.gap)
            .background {
                TwigLine(isFirst: isFirst, isLast: isLast)
                    .stroke(.tertiary, lineWidth: 1)
                    .accessibilityHidden(true)
            }
    }
}

/// Where quick actions run when that is not the host itself, such as a dev container. The same badge in
/// each section, so that the eye links them; Containers lists the container itself.
struct PlaceMark: View {
    let place: String
    /// Whether the place runs. Nil = the rows below already say it.
    var isRunning: Bool? = nil

    var body: some View {
        HStack(spacing: 4) {
            if let isRunning { ToneMark(tone: isRunning ? .working : .quiet) }
            Image(systemName: "shippingbox").imageScale(.small).accessibilityHidden(true)
            Text(place).lineLimit(1).truncationMode(.middle)
            if isRunning == false { Text("stopped") }
        }
        .font(.callout)
        .foregroundStyle(.secondary)
        .padding(.horizontal, 6)
        .padding(.vertical, 1)
        .background(.quaternary, in: Capsule())
        .help(help)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(help)
    }

    private var help: String {
        switch isRunning {
        case false?: "Runs in the \(place), which is stopped"
        default: "Runs in the \(place), not on the host itself"
        }
    }
}

/// The quick actions of one host in the menu-bar panel: what needs the user, and one way to continue. The
/// core decides which rows show. Questions, logs and errors show below their row: a sheet would take the
/// focus from the panel.
private struct PanelActions: View {
    let host: HostSettings
    @Binding var asked: AskedAction?
    /// Opens the main window at this host, on a tab.
    let show: (HostTab) -> Void
    @Environment(AppModel.self) private var model

    private var isBusy: Bool { model.runningActions[host.id] != nil || model.actionReads[host.id] != nil }

    /// A log that comes while a question is open waits for the answer.
    private var shownResult: ActionResult? {
        model.actionResults[host.id].flatMap { $0.text == nil || asked == nil ? $0 : nil }
    }

    var body: some View {
        if host.sshName != nil, model.actionRoute(of: host) != nil {
            VStack(alignment: .leading, spacing: 8) {
                if let panel = model.panel(of: host) {
                    let rows = panel.needs + panel.others
                    Group {
                        ForEach(panel.needs, id: \.id) { panelRow($0) }
                        if let more = panel.moreNeeds { line(more).fontWeight(.medium) }
                        ForEach(panel.others, id: \.id) { panelRow($0) }
                        if let running = panel.running { line(running).foregroundStyle(.secondary) }
                    }
                    // Its row can be gone after the action.
                    if let ended = shownResult, !rows.contains(where: { $0.isOf(ended.action) }) {
                        result(ended)
                    }
                } else if model.actionReads[host.id] != nil {
                    HStack(spacing: 6) {
                        ProgressView().controlSize(.small)
                        Text("Reading quick actions…")
                    }
                    .font(.callout)
                    .foregroundStyle(.secondary)
                }
            }
        }
    }

    /// It opens the overview, which has all of it.
    private func line(_ text: String) -> some View {
        Button { show(.overview) } label: {
            Text(text)
                .font(.callout)
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("Show the overview of \(host.name)")
    }

    @ViewBuilder
    private func panelRow(_ row: PanelRow) -> some View {
        let running = model.runningActions[host.id].flatMap { row.isOf($0) ? $0 : nil }
        HStack(spacing: 6) {
            Button { show(HostTab.of(row.section)) } label: {
                HStack(spacing: 6) {
                    if running == nil {
                        KindMark(kind: row.kind, tone: row.tone)
                    } else {
                        ProgressView().controlSize(.mini).frame(width: 20).accessibilityHidden(true)
                    }
                    VStack(alignment: .leading, spacing: 1) {
                        Text(row.title).lineLimit(1).truncationMode(.middle)
                        Text(running.map { "\($0.label)…" } ?? row.subtitle)
                            .font(.callout)
                            .foregroundStyle(row.tone == .waiting || row.tone == .failed ? .primary : .secondary)
                            .lineLimit(2)
                            .multilineTextAlignment(.leading)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(row.subtitle)
            .accessibilityElement(children: .combine)
            .accessibilityHint("Shows it in the main window")
            Group {
                ForEach(row.buttons, id: \.label) { button($0) }
                if !row.menu.isEmpty { menu(row) }
            }
            .disabled(isBusy)
        }
        // Read again each time the panel opens, so these may be old for a moment.
        .opacity(model.actionReads[host.id] != nil ? 0.6 : 1)
        if let asked, asked.hostId == host.id, row.isOf(asked.action) { question(asked) }
        if let ended = shownResult, row.isOf(ended.action) { result(ended) }
    }

    private func button(_ action: QuickAction) -> some View {
        Button { perform(action) } label: {
            // The whole label would leave no room for the row.
            Text(action.label.hasPrefix("Open in ") ? "Open" : action.label)
        }
        .buttonStyle(.bordered)
        .controlSize(.small)
        .fixedSize()
        .help("\(action.label) \(action.title)")
        .accessibilityLabel("\(action.label) \(action.title)")
    }

    private func menu(_ row: PanelRow) -> some View {
        Menu {
            ForEach(row.menu, id: \.label) { action in
                Button { perform(action) } label: { Label(action.label, systemImage: action.symbol ?? "circle") }
            }
        } label: {
            Image(systemName: "ellipsis").frame(width: 16, height: 16)
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("More for \(row.title)")
        .accessibilityLabel("More for \(row.title)")
    }

    /// Only one question or log is open at a time, across all hosts.
    private func perform(_ action: QuickAction) {
        asked = nil
        model.closeLogs()
        if opensOnMac(action: action) {
            model.open(action, on: host.id)
        } else if action.question == nil {
            model.run(action, on: host.id)
        } else {
            asked = AskedAction(action: action, hostId: host.id)
        }
    }

    /// Shows the whole command, however long it is: the user approves exactly this.
    private func question(_ asked: AskedAction) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(asked.action.question ?? "").fixedSize(horizontal: false, vertical: true)
            if let command = asked.action.command {
                ScrollView {
                    Text(command)
                        .font(.caption.monospaced())
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 100)
            }
            HStack {
                Spacer()
                Button("Cancel") { self.asked = nil }
                Button(asked.action.label) {
                    self.asked = nil
                    model.run(asked.action, on: asked.hostId)
                }
                .buttonStyle(.borderedProminent)
            }
        }
        .font(.callout)
        .padding(8)
        .background(.quinary, in: RoundedRectangle(cornerRadius: 6))
    }

    @ViewBuilder
    private func result(_ ended: ActionResult) -> some View {
        if let text = ended.text {
            VStack(alignment: .leading, spacing: 6) {
                Text("\(ended.action.label): \(ended.action.title)").fontWeight(.medium)
                ScrollView([.horizontal, .vertical]) {
                    Text(text.isEmpty ? "The log is empty." : text)
                        .font(.caption.monospaced())
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .defaultScrollAnchor(.bottomLeading)
                .frame(height: 180)
                HStack {
                    Spacer()
                    Button("Done") { model.dismissActionResult(host.id) }
                }
            }
            .font(.callout)
            .padding(8)
            .background(.quinary, in: RoundedRectangle(cornerRadius: 6))
        } else if let text = ended.problem {
            problem(text) { model.dismissActionResult(host.id) }
        }
    }

    /// Red only for the mark: red text is hard to read.
    private func problem(_ text: String, dismiss: (() -> Void)? = nil) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.red).accessibilityHidden(true)
            Text(text).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 4)
            if let dismiss { Button("OK", action: dismiss) }
        }
        .font(.callout)
    }
}

extension PanelRow {
    /// Different for each row of a host.
    fileprivate var id: String { "\(section)/\(item)" }

    fileprivate func isOf(_ action: QuickAction) -> Bool { action.section == section && action.item == item }
}

extension OverviewRow {
    /// Different for each row of a project.
    fileprivate var id: String {
        switch self {
        case .item(let shown): "\(shown.section)/\(shown.item.id)"
        case .stack(let name, let items): "stack/\(name)/\(items.first?.item.id ?? "")"
        }
    }

    fileprivate var items: [QuickActionItem] {
        switch self {
        case .item(let shown): [shown.item]
        case .stack(_, let items): items.map(\.item)
        }
    }
}

extension QuickActionItem {
    /// It offers to start its dev container, which is stopped then.
    fileprivate var startsPlace: Bool { actions.contains { $0.label == "Start dev container" } }
}

extension QuickAction {
    /// Where the host page shows it.
    fileprivate enum Spot { case button, icon, menu }

    /// What only reads or opens something is one click away, but quieter. What fits none of these gets a
    /// button, so that it is never hidden.
    fileprivate var spot: Spot {
        if Self.icons.contains(label) { return .icon }
        return label == "Restart" || label.hasPrefix("Open in ") ? .menu : .button
    }

    /// In this order, each in its own column.
    fileprivate static let icons = ["Log", "Terminal"]

    /// Only for actions with a symbol that everyone knows. Nil = show the label.
    fileprivate var symbol: String? {
        switch label {
        case "Start", "Run": "play.fill"
        case "Stop": "stop.fill"
        case "Restart": "arrow.triangle.2.circlepath"
        case "Log": "doc.plaintext"
        case "Terminal": "terminal"
        case let label where label.hasPrefix("Open in "): "chevron.left.forwardslash.chevron.right"
        default: nil
        }
    }
}

extension ActionResult {
    /// Nil = nothing went wrong.
    var problem: String? {
        switch result {
        case .done, .started, .text: nil
        case .failed(let text), .unknown(let text): "\(action.label) \(action.title): \(text)"
        }
    }

    var text: String? {
        if case .text(let text) = result { text } else { nil }
    }
}

/// Reads the quick actions while the host is shown, and shows their questions and logs. For the whole
/// page, because its rows can come and go.
struct QuickActionDialogs: ViewModifier {
    let host: HostSettings
    @Binding var asked: AskedAction?
    @Environment(AppModel.self) private var model

    private struct Shown: Equatable {
        let host: HostSettings
        let route: SshRoute?
    }

    func body(content: Content) -> some View {
        let ended = model.actionResults[host.id]
        content
            .task(id: Shown(host: host, route: model.actionRoute(of: host))) {
                await model.refreshActions(of: host)
                // Only while the window is in front: it can stay open behind others for days.
                await model.readActionsAgain(
                    of: { [host] },
                    isVisible: { model.mainWindowInFront },
                    isAsking: { _ in asked != nil }
                )
            }
            .confirmationDialog(
                asked?.action.question ?? "",
                isPresented: Binding { asked != nil && asked?.action.command == nil } set: { if !$0 { asked = nil } },
                presenting: asked
            ) { asked in
                Button(asked.action.label, role: .destructive) { model.run(asked.action, on: asked.hostId) }
            }
            .sheet(isPresented: Binding { asked?.action.command != nil } set: { if !$0 { asked = nil } }) {
                if let question = asked, let command = question.action.command {
                    CommandQuestion(question: question.action.question ?? "", command: command, answer: question.action.label) {
                        asked = nil
                        if $0 { model.run(question.action, on: question.hostId) }
                    }
                }
            }
            .sheet(isPresented: Binding { ended?.text != nil } set: { if !$0 { model.dismissActionResult(host.id) } }) {
                if let ended, let text = ended.text {
                    LogView(title: "\(ended.action.label): \(ended.action.title)", text: text) {
                        model.dismissActionResult(host.id)
                    }
                }
            }
    }
}

/// Shows the whole command, however long it is: the user approves exactly this.
struct CommandQuestion: View {
    let question: String
    let command: String
    /// For the button.
    let answer: String
    /// True = yes.
    let close: (Bool) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(question).font(.headline).fixedSize(horizontal: false, vertical: true)
            ScrollView {
                Text(command)
                    .font(.callout.monospaced())
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { close(false) }.keyboardShortcut(.cancelAction)
                Button(answer) { close(true) }
            }
        }
        .padding()
        .frame(width: 520, height: 300)
    }
}

/// The last lines of a log, as they were when the user asked.
struct LogView: View {
    let title: String
    let text: String
    let close: () -> Void

    var body: some View {
        VStack(alignment: .leading) {
            Text(title).font(.headline)
            ScrollView([.horizontal, .vertical]) {
                Text(text.isEmpty ? "The log is empty." : text)
                    .font(.callout.monospaced())
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .defaultScrollAnchor(.bottomLeading)
            HStack {
                Spacer()
                Button("Done", action: close).keyboardShortcut(.defaultAction)
            }
        }
        .padding()
        .frame(minWidth: 600, minHeight: 400)
    }
}

struct MainView: View {
    static let windowID = "main"
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow
    @Environment(\.controlActiveState) private var activeState
    @Environment(\.colorScheme) private var colorScheme
    @State private var selection: String?
    /// Waits for the answer to its question.
    @State private var asked: AskedAction?

    private var selected: HostSettings? {
        model.settings.hosts.first { $0.id == selection } ?? model.primaryHost
    }

    var body: some View {
        NavigationSplitView {
            List(model.settings.hosts, id: \.id, selection: $selection) { host in
                Label(host.name, systemImage: model.shownStatus(of: host.id).symbol)
            }
            .navigationSplitViewColumnWidth(min: 160, ideal: 200)
        } detail: {
            if let host = selected {
                HostPage(host: host, asked: $asked)
                    .modifier(QuickActionDialogs(host: host, asked: $asked))
                    .navigationTitle(host.name)
                    .safeAreaInset(edge: .bottom, spacing: 0) { notices }
            } else {
                ContentUnavailableView {
                    Label("No hosts", systemImage: "questionmark.circle")
                } description: {
                    Text(model.loadError ?? "Add a host to see how this Mac reaches it.")
                } actions: {
                    Button("Open Settings") { openWindow(id: SettingsView.windowID) }
                }
            }
        }
        .frame(minWidth: 640, minHeight: 420)
        // The Dock icon shows only while this window is open.
        .onAppear {
            selection = selection ?? model.primaryHost?.id
            NSApp.setActivationPolicy(.regular)
            NSApp.activate(ignoringOtherApps: true)
        }
        // A click in the menu-bar panel, also when this window is open already.
        .onChange(of: model.shownHost, initial: true) { _, id in
            guard let id else { return }
            selection = id
            model.shownHost = nil
        }
        .onChange(of: activeState, initial: true) { model.mainWindowInFront = activeState == .key }
        // The vitals and server builds of the hosts without a host agent.
        .task(id: activeState == .key) {
            if activeState == .key { await model.readHostsOverSsh() }
        }
        // The Dock icon follows the appearance: white on black in dark, black on white in light.
        .onChange(of: colorScheme, initial: true) {
            NSApp.applicationIconImage = NSImage(named: colorScheme == .dark ? "DockIconDark" : "DockIconLight")
        }
        .onDisappear {
            model.mainWindowInFront = false
            NSApp.setActivationPolicy(.accessory)
        }
    }

    /// About this Mac, not about one host. The page scrolls behind it.
    @ViewBuilder
    private var notices: some View {
        let failed = (model.editors ?? []).filter { $0.error != nil }
        if !model.warnings.isEmpty || !failed.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                UpdateWarnings(showsAdvice: true)
                ForEach(failed, id: \.editor.id) { state in
                    Text("\(state.editor.name) update check failed: \(state.error ?? "")")
                        .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                }
            }
            .padding()
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(.bar)
            .overlay(alignment: .top) { Divider() }
        }
    }
}
