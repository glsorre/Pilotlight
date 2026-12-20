import ServiceManagement
import SwiftUI

struct SettingsView: View {
    static let windowID = "settings"
    @Environment(AppModel.self) private var model
    @State private var draft = AppSettings(tailscale: nil, hosts: [], primaryHost: nil, relay: nil)
    @State private var saveError: String?

    var body: some View {
        VStack(spacing: 0) {
            if let error = model.loadError {
                Text("\(error)\nFix or delete this file, then open Pilotlight again.")
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
                    .padding()
            }
            TabView {
                HostsTab(draft: $draft).tabItem { Label("Hosts", systemImage: "desktopcomputer") }
                RelayTab(draft: $draft).tabItem { Label("Relay", systemImage: "antenna.radiowaves.left.and.right") }
                KeyTab(key: model.publicKey).tabItem { Label("SSH Key", systemImage: "key") }
                GeneralTab(draft: $draft).tabItem { Label("General", systemImage: "gearshape") }
            }
            HStack {
                Text(saveError ?? "").foregroundStyle(.red)
                Spacer()
                Button("Revert") { revert() }
                Button("Save") { save() }.keyboardShortcut("s")
            }
            .disabled(draft == model.settings || model.loadError != nil)
            .padding()
        }
        .frame(width: 640, height: 520)
        .onAppear {
            revert()
            NSApp.activate(ignoringOtherApps: true)
        }
        // The main window and the panel change the SSH route: saving this draft must not undo that.
        .onChange(of: model.settings) { _, new in
            for host in new.hosts {
                if let i = draft.hosts.firstIndex(where: { $0.id == host.id }) { draft.hosts[i].sshRoute = host.sshRoute }
            }
        }
    }

    private func revert() {
        draft = model.settings
        saveError = nil
    }

    private func save() {
        do {
            try model.save(draft)
            saveError = nil
        } catch {
            saveError = message(of: error)
        }
    }
}

private struct HostsTab: View {
    @Binding var draft: AppSettings
    @State private var selection: String?

    var body: some View {
        HStack(spacing: 0) {
            VStack(alignment: .leading) {
                List(draft.hosts, id: \.id, selection: $selection) { host in
                    Text(host.name.isEmpty ? "New host" : host.name)
                }
                HStack {
                    Button("Add host", systemImage: "plus", action: add)
                    Button("Remove host", systemImage: "minus", action: remove)
                        .disabled(selection == nil)
                }
                .labelStyle(.iconOnly)
                .padding(8)
            }
            .frame(width: 170)
            if let host = draft.hosts.first(where: { $0.id == selection }) {
                HostForm(host: binding(to: host), tailscale: draft.tailscale).id(host.id)
            } else {
                ContentUnavailableView("Select or add a host", systemImage: "desktopcomputer")
            }
        }
        .onAppear { selection = selection ?? draft.hosts.first?.id }
    }

    /// Looks the host up by id: an index would crash when a host is removed.
    private func binding(to host: HostSettings) -> Binding<HostSettings> {
        Binding {
            draft.hosts.first { $0.id == host.id } ?? host
        } set: { new in
            if let i = draft.hosts.firstIndex(where: { $0.id == host.id }) { draft.hosts[i] = new }
        }
    }

    private func add() {
        let host = HostSettings(
            id: UUID().uuidString, name: "", tailnetName: "", lanAddress: nil, macAddress: nil,
            sshName: nil, outsideAddress: nil, isMac: false)
        draft.hosts.append(host)
        selection = host.id
    }

    private func remove() {
        draft.hosts.removeAll { $0.id == selection }
        if draft.primaryHost == selection { draft.primaryHost = nil }
        selection = draft.hosts.first?.id
    }
}

private struct HostForm: View {
    @Binding var host: HostSettings
    let tailscale: String?

    var body: some View {
        Form {
            Section {
                TextField("Name", text: $host.name, prompt: Text("As in the relay's config"))
                TextField("Tailscale name", text: trimmed($host.tailnetName), prompt: Text("laptop or 100.64.0.2"))
                TextField("LAN address", text: optional($host.lanAddress), prompt: Text("192.168.1.10"))
                TextField("MAC address", text: optional($host.macAddress), prompt: Text("aa:bb:cc:dd:ee:ff"))
                TextField("SSH name", text: optional($host.sshName), prompt: Text("user@laptop"))
                TextField("SSH address outside Tailscale", text: optional($host.outsideAddress),
                          prompt: Text("home.example.com:22"))
                TextField("Host agent port", text: port, prompt: Text("7778, or empty without a host agent"))
                Toggle("This host is a Mac", isOn: $host.isMac)
            } footer: {
                if host.isMac {
                    Text("After a wake, Pilotlight uses the SSH name to keep this Mac awake. A Mac on battery may not wake.")
                }
            }
            if host.sshName != nil { ProjectFoldersSection(host: $host) }
            Section("Test") {
                TestButton(title: "Connection") { [host, tailscale] in
                    try describe(checkHost(tailscale: tailscale, host: host, listener: ProgressListener { _ in }))
                }
                if host.agentPort != nil {
                    TestButton(title: "Host agent") { [host] in
                        try checkAgent(host: host)
                        return "Works"
                    }
                }
                if host.sshName != nil {
                    TestButton(title: "SSH login") { [host] in
                        try checkSsh(folder: AppModel.sshFolder, host: host, route: .mesh)
                        return "Works"
                    }
                }
                if let address = host.outsideAddress {
                    TestButton(title: "SSH address outside Tailscale") {
                        try describe(checkOutsideAddress(address: address))
                    }
                    if host.sshName != nil {
                        TestButton(title: "SSH login outside Tailscale") { [host] in
                            try checkSsh(folder: AppModel.sshFolder, host: host, route: .outside)
                            return "Works"
                        }
                    }
                }
            }
            // A result belongs to the values it was tested with.
            .id(host)
        }
        .formStyle(.grouped)
    }

    /// Ignores what is not a port, such as letters.
    private var port: Binding<String> {
        Binding {
            host.agentPort.map(String.init) ?? ""
        } set: { new in
            let digits = new.trimmingCharacters(in: .whitespacesAndNewlines)
            if digits.isEmpty { host.agentPort = nil } else if let port = UInt16(digits) { host.agentPort = port }
        }
    }
}

/// Quick actions run the tasks of these folders only.
private struct ProjectFoldersSection: View {
    @Binding var host: HostSettings
    @Environment(AppModel.self) private var model
    @State private var new = ""
    @State private var suggestions: Result<[String], any Error>?
    @State private var isLooking = false

    var body: some View {
        Section {
            ForEach(host.projectFolders, id: \.self) { folder in
                HStack {
                    Text(folder).textSelection(.enabled)
                    Spacer()
                    Button("Remove") { host.projectFolders.removeAll { $0 == folder } }
                        .accessibilityLabel("Remove \(folder)")
                }
            }
            HStack {
                TextField("Add a folder", text: $new, prompt: Text("~/code/app or ~/code/*")).onSubmit(addNew)
                Button("Add", action: addNew).disabled(new.trimmingCharacters(in: .whitespaces).isEmpty)
            }
            LabeledContent("Folders in use on the host") {
                // The host must answer. The main window shows whether it does.
                Button("Look") { look() }.disabled(isLooking || model.actionRoute(of: host) == nil)
            }
            switch suggestions {
            case .success(let folders):
                let left = folders.filter { !host.projectFolders.contains($0) }
                if left.isEmpty { Text("No other folders found").foregroundStyle(.secondary) }
                ForEach(left, id: \.self) { folder in
                    HStack {
                        Text(folder).foregroundStyle(.secondary).textSelection(.enabled)
                        Spacer()
                        Button("Add") { add(folder) }.accessibilityLabel("Add \(folder)")
                    }
                }
            case .failure(let error):
                Text(message(of: error)).foregroundStyle(.red).textSelection(.enabled)
            case nil:
                if isLooking { ProgressView().controlSize(.small) }
            }
        } header: {
            Text("Project folders")
        } footer: {
            Text("Quick actions can run the tasks that these projects define. A * stands for any folder on one level, so it also approves projects that you add there later.")
        }
    }

    private func addNew() {
        add(new.trimmingCharacters(in: .whitespacesAndNewlines))
        new = ""
    }

    private func add(_ folder: String) {
        if !folder.isEmpty, !host.projectFolders.contains(folder) { host.projectFolders.append(folder) }
    }

    /// In dev containers and coding agent sessions. It never searches the disk.
    private func look() {
        guard let route = model.actionRoute(of: host) else { return }
        isLooking = true
        suggestions = nil
        Task { [host] in
            suggestions = await inBackground {
                try suggestProjectFolders(sshFolder: AppModel.sshFolder, host: host, route: route)
            }
            isLooking = false
        }
    }
}

private struct RelayTab: View {
    @Binding var draft: AppSettings

    var body: some View {
        Form {
            Section {
                TextField("Address", text: address, prompt: Text("100.64.0.1:7777"))
                TextField("LAN address", text: optional(lanAddress), prompt: Text("192.168.1.2"))
                    .disabled(draft.relay == nil)
            } footer: {
                Text("Leave the address empty if you have no relay.")
            }
            if let relay = draft.relay {
                Section("Test") {
                    TestButton(title: "Relay") { [tailscale = draft.tailscale] in
                        try describe(checkRelay(tailscale: tailscale, relay: relay))
                    }
                }
                .id(relay)
            }
        }
        .formStyle(.grouped)
    }

    /// An empty address means no relay.
    private var address: Binding<String> {
        trimmed(Binding {
            draft.relay?.address ?? ""
        } set: { new in
            var relay = draft.relay ?? RelaySettings(address: "", lanAddress: nil)
            relay.address = new
            draft.relay = relay.address.isEmpty ? nil : relay
        })
    }

    private var lanAddress: Binding<String?> {
        Binding { draft.relay?.lanAddress } set: { draft.relay?.lanAddress = $0 }
    }
}

private struct KeyTab: View {
    let key: Result<String, any Error>?

    var body: some View {
        Form {
            Section("Pilotlight's public key") {
                switch key {
                case .success(let text):
                    Text(text).font(.body.monospaced()).textSelection(.enabled)
                    Button("Copy") {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(text, forType: .string)
                    }
                case .failure(let error):
                    Text(message(of: error)).foregroundStyle(.red)
                case nil:
                    ProgressView()
                }
            }
            Section("Add it to each host") {
                Text("1. Copy the key.")
                Text("2. On the host, add it as a new line where the host keeps its allowed keys. Often that is ~/.ssh/authorized_keys, but some hosts use another file. To find it, run: sudo sshd -T | grep -i authorizedkeys")
                    .textSelection(.enabled)
                Text("3. On a Mac host, also turn on Remote Login in System Settings > General > Sharing.")
                Text("4. Enter the host's SSH name under Hosts, then press Test next to SSH login.")
            }
        }
        .formStyle(.grouped)
    }
}

private struct GeneralTab: View {
    @Binding var draft: AppSettings
    @State private var openAtLogin = SMAppService.mainApp.status == .enabled
    @State private var loginMessage: String?

    var body: some View {
        Form {
            Picker("Host in the menu bar", selection: $draft.primaryHost) {
                Text("First host").tag(String?.none)
                ForEach(draft.hosts, id: \.id) { Text($0.name).tag(Optional($0.id)) }
            }
            TextField("Tailscale program", text: optional($draft.tailscale), prompt: Text("Found automatically"))
            Section {
                // Takes effect at once: macOS keeps this setting, not Pilotlight's file.
                Toggle("Open at login", isOn: Binding { openAtLogin } set: { setOpenAtLogin($0) })
            } footer: {
                if let loginMessage { Text(loginMessage) }
            }
        }
        .formStyle(.grouped)
    }

    private func setOpenAtLogin(_ on: Bool) {
        let service = SMAppService.mainApp
        loginMessage = nil
        do {
            if on { try service.register() } else { try service.unregister() }
        } catch {
            loginMessage = error.localizedDescription
        }
        if service.status == .requiresApproval {
            loginMessage = "Allow Pilotlight in System Settings > General > Login Items."
        }
        openAtLogin = service.status == .enabled
    }
}

/// Runs one check off the main thread and shows its result next to the button.
private struct TestButton: View {
    let title: String
    let check: @Sendable () throws -> String
    @State private var running = false
    @State private var result: Result<String, any Error>?

    var body: some View {
        LabeledContent(title) {
            VStack(alignment: .trailing) {
                Button("Test") {
                    running = true
                    Task {
                        result = await inBackground(check)
                        running = false
                    }
                }
                .disabled(running)
                .accessibilityLabel("Test \(title)")
                if running {
                    ProgressView().controlSize(.small)
                } else {
                    switch result {
                    case .success(let text): Label(text, systemImage: "checkmark.circle")
                    case .failure(let error): Label(message(of: error), systemImage: "xmark.circle").foregroundStyle(.red)
                    case nil: EmptyView()
                    }
                }
            }
            .textSelection(.enabled)
        }
    }
}

private func describe(_ status: Status) throws -> String {
    let text = "\(status.path.label): \(status.detail)"
    if status.path == .unreachable { throw CoreError.Failed(message: text) }
    return text
}

/// Pasted addresses often carry a space or a line break.
private func trimmed(_ text: Binding<String>) -> Binding<String> {
    Binding { text.wrappedValue } set: { text.wrappedValue = $0.trimmingCharacters(in: .whitespacesAndNewlines) }
}

/// An empty field means "not set".
private func optional(_ text: Binding<String?>) -> Binding<String> {
    trimmed(Binding { text.wrappedValue ?? "" } set: { text.wrappedValue = $0.isEmpty ? nil : $0 })
}
