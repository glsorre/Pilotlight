import ServiceManagement
import SwiftUI

struct SettingsView: View {
    static let windowID = "settings"
    @Environment(AppModel.self) private var model
    @State private var draft = AppSettings(tailscale: nil, hosts: [], primaryHost: nil, lans: [])
    @State private var saveError: String?
    @State private var tab = SettingsTab.hosts
    /// The host that a host page asked for, until the Hosts tab has selected it.
    @State private var askedHost: String?

    var body: some View {
        VStack(spacing: 0) {
            if let error = model.loadError {
                Label {
                    Text("\(error)\nFix or delete this file, then open Pilotlight again.").textSelection(.enabled)
                } icon: {
                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.red)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding()
            }
            TabView(selection: $tab) {
                HostsTab(draft: $draft, askedHost: $askedHost)
                    .tabItem { Label("Hosts", systemImage: "desktopcomputer") }
                    .tag(SettingsTab.hosts)
                LansTab(draft: $draft)
                    .tabItem { Label("LANs", systemImage: "network") }
                    .tag(SettingsTab.lans)
                KeyTab(key: model.publicKey)
                    .tabItem { Label("SSH Key", systemImage: "key") }
                    .tag(SettingsTab.key)
                GeneralTab(draft: $draft)
                    .tabItem { Label("General", systemImage: "gearshape") }
                    .tag(SettingsTab.general)
            }
            Divider()
            HStack(spacing: 8) {
                if let saveError {
                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.red).accessibilityHidden(true)
                    Text(saveError).textSelection(.enabled)
                } else if hasChanges {
                    Image(systemName: "circle.fill").font(.system(size: 7)).foregroundStyle(.orange)
                        .accessibilityHidden(true)
                    Text("Unsaved changes").foregroundStyle(.secondary)
                }
                Spacer()
                Group {
                    Button("Revert") { revert() }
                    Button("Save") { save() }
                        .keyboardShortcut("s")
                        .buttonStyle(.borderedProminent)
                }
                .disabled(!hasChanges || model.loadError != nil)
            }
            .padding()
        }
        .frame(width: 680, height: 600)
        .onAppear {
            revert()
            NSApp.activate(ignoringOtherApps: true)
        }
        // The Settings button of a host page: that host, also when this window is open already.
        .onChange(of: model.settingsHost, initial: true) { _, id in
            guard let id else { return }
            tab = .hosts
            askedHost = id
            model.settingsHost = nil
        }
        // The main window and the panel change the SSH route and the pins: saving this draft must not
        // undo that.
        .onChange(of: model.settings) { _, new in
            for host in new.hosts {
                guard let i = draft.hosts.firstIndex(where: { $0.id == host.id }) else { continue }
                draft.hosts[i].sshRoute = host.sshRoute
                draft.hosts[i].pinned = host.pinned
            }
        }
    }

    private var hasChanges: Bool { draft != model.settings }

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

private enum SettingsTab: Hashable {
    case hosts, lans, key, general
}

/// The usual control of a Mac: a framed list, with its add and remove buttons joined below it.
private struct SideList<Rows: View>: View {
    /// What one row is, for the buttons.
    let noun: String
    @Binding var selection: String?
    let add: () -> Void
    let remove: () -> Void
    @ViewBuilder let rows: Rows

    var body: some View {
        VStack(spacing: 0) {
            List(selection: $selection) { rows }
                .listStyle(.plain)
            Divider()
            HStack(spacing: 0) {
                barButton("Add \(noun)", symbol: "plus", action: add)
                Divider()
                barButton("Remove \(noun)", symbol: "minus", action: remove)
                    .disabled(selection == nil)
                Divider()
                Spacer()
            }
            .frame(height: 22)
        }
        .background(Color(nsColor: .controlBackgroundColor))
        .overlay(Rectangle().strokeBorder(Color(nsColor: .separatorColor)))
        .padding(12)
        .frame(width: 214)
    }

    private func barButton(_ title: String, symbol: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 11, weight: .medium))
                .frame(width: 24, height: 22)
                .contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .help(title)
        .accessibilityLabel(title)
    }
}

private struct HostsTab: View {
    @Binding var draft: AppSettings
    @Binding var askedHost: String?
    @Environment(AppModel.self) private var model
    @State private var selection: String?

    var body: some View {
        HStack(spacing: 0) {
            SideList(noun: "host", selection: $selection, add: add, remove: remove) {
                ForEach(draft.hosts, id: \.id) { host in
                    // The state of the saved host: a new one has none yet.
                    Label {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(host.name.isEmpty ? "New host" : host.name)
                            if !host.tailnetName.isEmpty {
                                Text(host.tailnetName).font(.caption).foregroundStyle(.secondary)
                            }
                        }
                    } icon: {
                        Image(systemName: model.statuses[host.id].symbol)
                    }
                }
            }
            if let host = draft.hosts.first(where: { $0.id == selection }) {
                HostForm(host: binding(to: host), lans: draft.lans, tailscale: draft.tailscale).id(host.id)
            } else {
                ContentUnavailableView("Select or add a host", systemImage: "desktopcomputer")
            }
        }
        .onAppear { selection = askedHost ?? selection ?? draft.hosts.first?.id }
        .onChange(of: askedHost, initial: true) { _, id in
            guard let id else { return }
            selection = id
            askedHost = nil
        }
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
            id: UUID().uuidString, name: "", lan: draft.lans.first?.id ?? "", tailnetName: "", lanAddress: nil,
            macAddress: nil, sshName: nil, outsideAddress: nil, isMac: false)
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
    let lans: [LanSettings]
    let tailscale: String?

    var body: some View {
        Form {
            Section {
                TextField("Name", text: $host.name, prompt: Text("As in the relay's config"))
                Toggle("This host is a Mac", isOn: $host.isMac)
                if lans.count > 1 {
                    Picker("LAN", selection: $host.lan) {
                        ForEach(lans, id: \.id) { Text($0.shownName).tag($0.id) }
                    }
                }
            } header: {
                SettingsHeader(title: "Host", symbol: "desktopcomputer")
            } footer: {
                if host.isMac {
                    Text("After a wake, Pilotlight uses the SSH name to keep this Mac awake. A Mac on battery may not wake.")
                }
            }
            Section {
                TextField("Tailscale name", text: trimmed($host.tailnetName), prompt: Text("laptop or 100.64.0.2"))
                TextField("Host agent port", text: port, prompt: Text("7778, or empty without a host agent"))
                // A result belongs to the values it was tested with.
                Group {
                    TestButton(title: "Connection") { [host, tailscale] in
                        try describe(checkHost(tailscale: tailscale, host: host, listener: ProgressListener { _ in }))
                    }
                    if host.agentPort != nil {
                        TestButton(title: "Host agent") { [host] in
                            try checkAgent(host: host)
                            return "Works"
                        }
                    }
                }
                .id(host)
            } header: {
                SettingsHeader(title: "Tailscale", symbol: "point.3.connected.trianglepath.dotted")
            }
            Section {
                TextField("MAC address", text: optional($host.macAddress), prompt: Text("aa:bb:cc:dd:ee:ff"))
                TextField("LAN address", text: optional($host.lanAddress), prompt: Text("192.168.1.10"))
            } header: {
                SettingsHeader(title: "Wake-on-LAN", symbol: "power")
            }
            Section {
                TextField("SSH name", text: optional($host.sshName), prompt: Text("user@laptop"))
                TextField("SSH address outside Tailscale", text: optional($host.outsideAddress),
                          prompt: Text("home.example.com:22"))
                Group {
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
                .id(host)
            } header: {
                SettingsHeader(title: "SSH", symbol: "terminal")
            }
            if host.sshName != nil { ProjectFoldersSection(host: $host) }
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
                        .controlSize(.small)
                        .accessibilityLabel("Remove \(folder)")
                }
            }
            HStack {
                TextField("Add a folder", text: $new, prompt: Text("~/code/app or ~/code/*")).onSubmit(addNew)
                Button("Add", action: addNew).disabled(new.trimmingCharacters(in: .whitespaces).isEmpty)
            }
            LabeledContent("Folders in use on the host") {
                // The host must answer. The main window shows whether it does.
                Button("Look", systemImage: "magnifyingglass") { look() }
                    .disabled(isLooking || model.actionRoute(of: host) == nil)
            }
            switch suggestions {
            case .success(let folders):
                let left = folders.filter { !host.projectFolders.contains($0) }
                if left.isEmpty { Text("No other folders found").foregroundStyle(.secondary) }
                ForEach(left, id: \.self) { folder in
                    HStack {
                        Text(folder).foregroundStyle(.secondary).textSelection(.enabled)
                        Spacer()
                        Button("Add") { add(folder) }
                            .controlSize(.small)
                            .accessibilityLabel("Add \(folder)")
                    }
                }
            case .failure(let error):
                Text(message(of: error)).foregroundStyle(.red).textSelection(.enabled)
            case nil:
                if isLooking { ProgressView().controlSize(.small) }
            }
        } header: {
            SettingsHeader(title: "Project folders", symbol: "folder")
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

private extension LanSettings {
    var shownName: String { name.isEmpty ? "New LAN" : name }
}

/// Only the relay while there is one LAN: most users never need to know about LANs.
private struct LansTab: View {
    @Binding var draft: AppSettings
    @State private var selection: String?
    @State private var removeError: String?

    var body: some View {
        HStack(spacing: 0) {
            if draft.lans.count > 1 {
                SideList(noun: "LAN", selection: $selection, add: add, remove: remove) {
                    ForEach(draft.lans, id: \.id) { lan in
                        Label(lan.shownName, systemImage: "network")
                    }
                }
                if let lan = draft.lans.first(where: { $0.id == selection }) {
                    LanForm(lan: binding(to: lan), tailscale: draft.tailscale, addLan: nil).id(lan.id)
                } else {
                    ContentUnavailableView("Select or add a LAN", systemImage: "network")
                }
            } else if let lan = draft.lans.first {
                LanForm(lan: binding(to: lan), tailscale: draft.tailscale, addLan: add).id(lan.id)
            } else {
                // Only if the settings file cannot be read.
                ContentUnavailableView("No LANs", systemImage: "network")
            }
        }
        .onAppear { selection = selection ?? draft.lans.first?.id }
        .alert("This LAN cannot be removed", isPresented: Binding { removeError != nil } set: { if !$0 { removeError = nil } }) {
            Button("OK") {}
        } message: {
            Text(removeError ?? "")
        }
    }

    /// Looks the LAN up by id: an index would crash when a LAN is removed.
    private func binding(to lan: LanSettings) -> Binding<LanSettings> {
        Binding {
            draft.lans.first { $0.id == lan.id } ?? lan
        } set: { new in
            if let i = draft.lans.firstIndex(where: { $0.id == lan.id }) { draft.lans[i] = new }
        }
    }

    private func add() {
        let lan = LanSettings(id: UUID().uuidString, name: "", relay: nil)
        draft.lans.append(lan)
        selection = lan.id
    }

    private func remove() {
        guard let id = selection else { return }
        do {
            draft = try removeLan(settings: draft, id: id)
            selection = draft.lans.first?.id
        } catch {
            removeError = message(of: error)
        }
    }
}

private struct LanForm: View {
    @Binding var lan: LanSettings
    let tailscale: String?
    /// Nil = there are several LANs, so this one shows its name, and the list has the button.
    let addLan: (() -> Void)?

    var body: some View {
        Form {
            if addLan == nil {
                Section {
                    TextField("Name", text: $lan.name, prompt: Text("Office"))
                } header: {
                    SettingsHeader(title: "LAN", symbol: "network")
                }
            }
            Section {
                TextField("Address", text: address, prompt: Text("100.64.0.1:7777"))
                TextField("LAN address", text: optional(lanAddress), prompt: Text("192.168.1.2"))
                    .disabled(lan.relay == nil)
                if let relay = lan.relay {
                    TestButton(title: "Relay") { [tailscale] in
                        try describe(checkRelay(tailscale: tailscale, relay: relay))
                    }
                    .id(relay)
                }
            } header: {
                SettingsHeader(title: "Relay", symbol: "antenna.radiowaves.left.and.right")
            } footer: {
                Text("Leave the address empty if this LAN has no relay.")
            }
            if let addLan {
                Section {
                    LabeledContent("Hosts on another LAN") {
                        Button("Add LAN", systemImage: "plus", action: addLan)
                    }
                } footer: {
                    Text("A wake packet stays inside one LAN, so each LAN needs its own relay.")
                }
            }
        }
        .formStyle(.grouped)
    }

    /// An empty address means no relay.
    private var address: Binding<String> {
        trimmed(Binding {
            lan.relay?.address ?? ""
        } set: { new in
            var relay = lan.relay ?? RelaySettings(address: "", lanAddress: nil)
            relay.address = new
            lan.relay = relay.address.isEmpty ? nil : relay
        })
    }

    private var lanAddress: Binding<String?> {
        Binding { lan.relay?.lanAddress } set: { lan.relay?.lanAddress = $0 }
    }
}

private struct KeyTab: View {
    let key: Result<String, any Error>?

    var body: some View {
        Form {
            Section {
                switch key {
                case .success(let text):
                    Text(text).font(.body.monospaced()).textSelection(.enabled)
                    CopyButton(text: text)
                case .failure(let error):
                    Label {
                        Text(message(of: error)).textSelection(.enabled)
                    } icon: {
                        Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.red)
                    }
                case nil:
                    ProgressView()
                }
            } header: {
                SettingsHeader(title: "Pilotlight's public key", symbol: "key")
            }
            Section {
                Text("1. Copy the key.")
                VStack(alignment: .leading, spacing: 6) {
                    Text("2. On the host, add it as a new line where the host keeps its allowed keys. Often that is ~/.ssh/authorized_keys, but some hosts use another file. To find it, run:")
                    HStack {
                        Text(findCommand).font(.callout.monospaced()).textSelection(.enabled)
                        Spacer()
                        CopyButton(text: findCommand)
                    }
                }
                Text("3. On a Mac host, also turn on Remote Login in System Settings > General > Sharing.")
                Text("4. Enter the host's SSH name under Hosts, then press Test next to SSH login.")
            } header: {
                SettingsHeader(title: "Add it to each host", symbol: "list.number")
            }
        }
        .formStyle(.grouped)
    }

    private let findCommand = "sudo sshd -T | grep -i authorizedkeys"
}

/// Says for a moment that it worked.
private struct CopyButton: View {
    let text: String
    @State private var copied = false

    var body: some View {
        Button {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
            copied = true
            Task {
                try? await Task.sleep(for: .seconds(2))
                copied = false
            }
        } label: {
            Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc")
        }
    }
}

/// The title of a section, with a symbol that is only decoration.
private struct SettingsHeader: View {
    let title: String
    let symbol: String

    var body: some View {
        Label(title, systemImage: symbol)
    }
}

private struct GeneralTab: View {
    @Binding var draft: AppSettings
    @State private var openAtLogin = SMAppService.mainApp.status == .enabled
    @State private var loginMessage: String?

    var body: some View {
        Form {
            Section {
                Picker("Host in the menu bar", selection: $draft.primaryHost) {
                    Text("First host").tag(String?.none)
                    ForEach(draft.hosts, id: \.id) { Text($0.name).tag(Optional($0.id)) }
                }
            } header: {
                SettingsHeader(title: "Menu bar", symbol: "menubar.rectangle")
            }
            EditorSection(draft: $draft)
            OpenWithSection(draft: $draft)
            Section {
                TextField("Tailscale program", text: optional($draft.tailscale), prompt: Text("Found automatically"))
            } header: {
                SettingsHeader(title: "Tailscale", symbol: "point.3.connected.trianglepath.dotted")
            }
            Section {
                // Takes effect at once: macOS keeps this setting, not Pilotlight's file.
                Toggle("Open at login", isOn: Binding { openAtLogin } set: { setOpenAtLogin($0) })
            } header: {
                SettingsHeader(title: "Startup", symbol: "power.circle")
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

/// The editor for all hosts: the server status of each host is about it, and it opens dev containers.
/// Only installed editors, and the chosen one also when it is gone.
private struct EditorSection: View {
    @Binding var draft: AppSettings

    var body: some View {
        let knownEditors = editors()
        Section {
            // None means the first installed editor: the picker shows it as chosen.
            Picker(
                "Editor",
                selection: Binding {
                    draft.editor ?? (knownEditors.first(where: isInstalled) ?? knownEditors.first)
                        .map { .app(bundleId: $0.bundleId) }
                } set: {
                    draft.editor = $0
                }
            ) {
                ForEach(shown(knownEditors, chosen: draft.editor), id: \.bundleId) {
                    Text(label(of: $0)).tag(AppChoice?.some(.app(bundleId: $0.bundleId)))
                }
                Text("Off").tag(AppChoice?.some(.off))
            }
        } header: {
            SettingsHeader(title: "Editor", symbol: "chevron.left.forwardslash.chevron.right")
        } footer: {
            if draft.editor == .off {
                Text("No Open button for dev containers. The server status shows every installed editor.")
            } else {
                Text("For the server status of each host, and the Open button of dev containers, on all hosts.")
            }
        }
    }
}

/// The app that opens a terminal in a container, for all hosts. Only installed apps, and the chosen one
/// also when it is gone.
private struct OpenWithSection: View {
    @Binding var draft: AppSettings

    var body: some View {
        Section {
            Picker("Terminal app", selection: $draft.terminalApp) {
                Text(systemDefaultLabel).tag(AppChoice?.none)
                ForEach(shown(terminalApps(), chosen: draft.terminalApp), id: \.bundleId) {
                    Text(label(of: $0)).tag(AppChoice?.some(.app(bundleId: $0.bundleId)))
                }
                Text("Off").tag(AppChoice?.some(.off))
            }
        } header: {
            SettingsHeader(title: "Containers", symbol: "shippingbox")
        } footer: {
            if draft.terminalApp == .off, let folder = Terminal.scriptsFolder {
                // The sandbox lets the app write there only through the Save panel.
                Text("If you saved \(terminalScriptName()) for Pilotlight, it stays in \(folder.path). Delete it there to remove it.")
                    .textSelection(.enabled)
            } else {
                Text("For the Terminal button of running containers, on all hosts.")
            }
        }
    }

    private var systemDefaultLabel: String {
        guard let app = Terminal.systemDefault else { return "System default" }
        return "System default (\(FileManager.default.displayName(atPath: app.path)))"
    }
}

private func isInstalled(_ app: KnownApp) -> Bool {
    NSWorkspace.shared.urlForApplication(withBundleIdentifier: app.bundleId) != nil
}

private func shown(_ apps: [KnownApp], chosen: AppChoice?) -> [KnownApp] {
    apps.filter { isInstalled($0) || chosen == .app(bundleId: $0.bundleId) }
}

private func label(of app: KnownApp) -> String {
    isInstalled(app) ? app.name : "\(app.name) (not installed)"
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
                Button("Test", systemImage: "play.circle") {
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
                    case .success(let text):
                        Label {
                            Text(text)
                        } icon: {
                            Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
                        }
                    case .failure(let error):
                        Label {
                            Text(message(of: error))
                        } icon: {
                            Image(systemName: "xmark.circle.fill").foregroundStyle(.red)
                        }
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
