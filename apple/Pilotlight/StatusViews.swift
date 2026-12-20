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

struct HostRow: View {
    let host: HostSettings
    let status: Status?

    var body: some View {
        HStack {
            Image(systemName: status.symbol).frame(width: 20)
            Text(host.name)
            Spacer()
            Text(status.label).foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .combine)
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
                Button("Cancel") { model.endWake(host.id) }
            }
        case .finished(let result):
            message(result.message).foregroundStyle(result.outcome == .up ? Color.primary : Color.red)
            HStack {
                if result.outcome != .up { Button("Wake again") { model.wake(host) } }
                Button("OK") { model.endWake(host.id) }
            }
        case nil:
            if model.statuses[host.id]?.path.answers == false {
                Button("Wake") { model.wake(host) }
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
        ForEach(model.warnings, id: \.quality) { warning in
            VStack(alignment: .leading, spacing: 4) {
                Label(warning.text, systemImage: "exclamationmark.triangle")
                if showsAdvice { Text(warning.advice).foregroundStyle(.secondary) }
                if model.reminders.contains(warning.quality) {
                    HStack {
                        Text("Reminder set").foregroundStyle(.secondary)
                        Button("Cancel") { model.cancelReminder(warning.quality) }
                            .accessibilityLabel("Cancel the reminder")
                    }
                } else {
                    Button("Remind me at home") { model.remindAtHome(warning.quality) }
                }
                if let error = model.reminderError { Text(error).foregroundStyle(.red) }
            }
            .font(.callout)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// What the menu-bar icon opens.
struct PanelView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let error = model.loadError {
                Text(error).foregroundStyle(.red)
            } else if model.settings.hosts.isEmpty {
                Text("No hosts yet. Add one in Settings.").foregroundStyle(.secondary)
            }
            ForEach(model.settings.hosts, id: \.id) { host in
                HostRow(host: host, status: model.statuses[host.id])
                WakeView(host: host)
            }
            UpdateWarnings()
            Divider()
            // Without a Dock icon the app is not active, and its windows would open behind others.
            Button("Open Pilotlight") {
                NSApp.activate(ignoringOtherApps: true)
                openWindow(id: MainView.windowID)
            }
            Button("Settings") {
                NSApp.activate(ignoringOtherApps: true)
                openWindow(id: SettingsView.windowID)
            }
            Button("Quit Pilotlight") { NSApp.terminate(nil) }
        }
        .buttonStyle(.borderless)
        .padding(12)
        .frame(width: 280)
    }
}

struct MainView: View {
    static let windowID = "main"
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow
    @Environment(\.controlActiveState) private var activeState
    @State private var selection: String?

    private var selected: HostSettings? {
        model.settings.hosts.first { $0.id == selection } ?? model.primaryHost
    }

    var body: some View {
        NavigationSplitView {
            List(model.settings.hosts, id: \.id, selection: $selection) { host in
                Label(host.name, systemImage: model.statuses[host.id].symbol)
            }
            .navigationSplitViewColumnWidth(min: 160, ideal: 200)
        } detail: {
            if let host = selected {
                let status = model.statuses[host.id]
                ContentUnavailableView {
                    Label(status.label, systemImage: status.symbol)
                } description: {
                    Text(status?.explanation ?? "").textSelection(.enabled)
                    // While the host does not answer, its agent cannot either.
                    if status?.path.answers == true, let agent = model.agents[host.id] {
                        Text(agent).textSelection(.enabled)
                    }
                    ForEach(model.vsCodeLines(for: host), id: \.self) { line in
                        Text(line).textSelection(.enabled)
                    }
                } actions: {
                    WakeView(host: host).frame(maxWidth: 400)
                }
                .navigationTitle(host.name)
                .safeAreaInset(edge: .bottom) {
                    VStack(alignment: .leading, spacing: 8) {
                        UpdateWarnings(showsAdvice: true)
                        ForEach(model.editors ?? [], id: \.editor.quality) { state in
                            if let error = state.error {
                                Text("\(state.editor.name) update check failed: \(error)")
                                    .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                            }
                        }
                    }
                    .padding()
                }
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
        .frame(minWidth: 520, minHeight: 300)
        // The Dock icon shows only while this window is open.
        .onAppear {
            selection = selection ?? model.primaryHost?.id
            NSApp.setActivationPolicy(.regular)
            NSApp.activate(ignoringOtherApps: true)
        }
        .onChange(of: activeState, initial: true) { model.mainWindowInFront = activeState == .key }
        .onDisappear {
            model.mainWindowInFront = false
            NSApp.setActivationPolicy(.accessory)
        }
    }
}
