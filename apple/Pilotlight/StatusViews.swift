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

/// Which address quick actions use. It does not change how the Mac reaches the host.
struct SshRouteSection: View {
    let host: HostSettings
    @Environment(AppModel.self) private var model

    var body: some View {
        Section {
            Picker("SSH route", selection: Binding { host.sshRoute } set: { model.setSshRoute($0, of: host.id) }) {
                Text("Automatic").tag(SshRoute?.none)
                ForEach([SshRoute.mesh, .outside], id: \.self) { Text($0.label).tag(Optional($0)) }
            }
        } footer: {
            VStack(alignment: .leading) {
                Text(address)
                if let error = model.routeErrors[host.id] { Text(error).foregroundStyle(.red) }
            }
            .textSelection(.enabled)
        }
    }

    private var address: String {
        let status = model.statuses[host.id]
        guard let route = activeSshRoute(host: host, path: status?.path) else {
            return status == nil ? "Checking the host…" : "No address while the host does not answer."
        }
        do {
            return "Quick actions use \(try sshAddress(host: host, route: route))"
        } catch {
            return message(of: error)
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
                SshRouteOverride(host: host)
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

/// How the Mac reaches the host, and what can be done about it.
struct HostHeader: View {
    let host: HostSettings
    @Environment(AppModel.self) private var model

    var body: some View {
        let status = model.statuses[host.id]
        let answers = status?.path.answers == true
        // While the host does not answer, its agent cannot either.
        let facts = (answers ? [model.agents[host.id]].compactMap { $0 } : []) + model.vsCodeLines(for: host)
        Section {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: status.symbol)
                    .font(.title)
                    .foregroundStyle(answers ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary))
                    .frame(width: 36)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    Text(status.label).font(.title2.weight(.semibold))
                    if let status { Text(status.explanation).foregroundStyle(.secondary) }
                }
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.vertical, 4)
            if model.wakes[host.id] != nil {
                WakeView(host: host)
            } else if status?.path.answers == false {
                WakeView(host: host).buttonStyle(.borderedProminent)
            }
            if !facts.isEmpty {
                VStack(alignment: .leading, spacing: 3) {
                    ForEach(facts, id: \.self) { Text($0) }
                }
                .font(.callout)
                .foregroundStyle(.secondary)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

// SwiftUI can mix up rows with the same id in one form, also if they are in different sections.
extension VitalsSummary {
    fileprivate var pageId: String { "vitals/\(title)" }

    /// Only decoration: a section that is new to the app gets the last one.
    fileprivate var symbol: String {
        switch title {
        case "CPU": "cpu"
        case "Memory": "memorychip"
        case "GPU": "cube"
        case "Temperature": "thermometer.medium"
        case "Disk": "internaldrive"
        case "Network": "network"
        case "Coding agents": "terminal"
        case "Containers": "shippingbox"
        case "Uptime": "clock"
        default: "gauge.medium"
        }
    }
}

extension QuickActionSection {
    fileprivate var pageId: String { "actions/\(title)" }
}

extension QuickActionItem {
    fileprivate var pageId: String { "action/\(id)" }
}

private struct IdentifiedReading: Identifiable {
    let section: String
    let reading: VitalsReading
    var id: String { "vitals/\(section)/\(reading.label)" }
}

/// What the host agent reports: one row for each section, and its details when the user wants them.
struct VitalsView: View {
    let summaries: [VitalsSummary]
    /// Titles. They stay open when the user selects another host, to compare the two.
    @State private var open: Set<String> = []

    var body: some View {
        Section("Vitals") {
            if summaries.isEmpty {
                Text("Update the host agent to see vitals").foregroundStyle(.secondary)
            }
            ForEach(summaries, id: \.pageId) { summary in
                row(summary)
                if open.contains(summary.title) {
                    ForEach(summary.details.map { IdentifiedReading(section: summary.title, reading: $0) }) {
                        VitalsRow(reading: $0.reading).font(.callout).padding(.leading, 28)
                    }
                }
            }
        }
    }

    private func row(_ summary: VitalsSummary) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 16) {
            if summary.details.isEmpty {
                title(summary)
            } else {
                let isOpen = open.contains(summary.title)
                Button {
                    open.formSymmetricDifference([summary.title])
                } label: {
                    HStack(spacing: 6) {
                        title(summary)
                        FoldMark(isOpen: isOpen)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(summary.title) details")
                .accessibilityValue(isOpen ? "Shown" : "Hidden")
            }
            Spacer(minLength: 0)
            VStack(alignment: .trailing, spacing: 6) {
                if let reason = summary.unavailable {
                    Text("Not available: \(reason)").foregroundStyle(.secondary)
                }
                ForEach(summary.lines, id: \.label) { VitalsLineView(line: $0) }
            }
            .multilineTextAlignment(.trailing)
            .textSelection(.enabled)
        }
    }

    private func title(_ summary: VitalsSummary) -> some View {
        HStack(spacing: 8) {
            Image(systemName: summary.symbol).foregroundStyle(.secondary).frame(width: 20).accessibilityHidden(true)
            Text(summary.title)
        }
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

/// The meters are all at the right edge, so that they can be compared.
struct VitalsLineView: View {
    let line: VitalsLine

    var body: some View {
        HStack(spacing: 8) {
            if !line.label.isEmpty { Text(line.label).foregroundStyle(.secondary) }
            if line.isAlmostFull {
                Image(systemName: "exclamationmark.triangle.fill")
                    .foregroundStyle(.orange)
                    .help("Almost full")
                    .accessibilityLabel("Almost full")
            }
            Text(line.text).monospacedDigit()
            if let share = line.share { Meter(share: share, isAlmostFull: line.isAlmostFull) }
        }
        .accessibilityElement(children: .combine)
    }
}

/// `share`: from 0 to 1. The text beside it says the same.
struct Meter: View {
    let share: Double
    let isAlmostFull: Bool
    private let width = 88.0
    private let height = 6.0

    var body: some View {
        ZStack(alignment: .leading) {
            Capsule().fill(.quaternary)
            if share > 0 {
                Capsule()
                    .fill(isAlmostFull ? AnyShapeStyle(.orange) : AnyShapeStyle(.tint))
                    .frame(width: max(width * min(share, 1), height))
            }
        }
        .frame(width: width, height: height)
        .accessibilityHidden(true)
    }
}

struct VitalsRow: View {
    let reading: VitalsReading

    var body: some View {
        if case .percents(let all) = reading.value {
            LabeledContent(reading.label) { Bars(percents: all) }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(reading.label)
                .accessibilityValue(vitalsText(value: reading.value) ?? "")
        } else if let text = vitalsText(value: reading.value) {
            LabeledContent(reading.label) { Text(text).monospacedDigit().textSelection(.enabled) }
        }
    }
}

/// One small bar for each value, from 0 to 100 percent.
struct Bars: View {
    let percents: [Double]
    private let height = 24.0

    var body: some View {
        HStack(spacing: 2) {
            ForEach(percents.indices, id: \.self) { i in
                ZStack(alignment: .bottom) {
                    Rectangle().fill(.quaternary)
                    Rectangle().fill(.tint).frame(height: height * min(max(percents[i] / 100, 0), 1))
                }
                .frame(minWidth: 1, maxWidth: 10)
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

/// What the user can do on the host over SSH. It does not know what the actions are about.
struct QuickActionsView: View {
    let host: HostSettings
    @Binding var asked: AskedAction?
    @State private var showsInactive = false
    /// Groups that show all their items.
    @State private var openGroups: Set<String> = []
    @Environment(AppModel.self) private var model

    private var isBusy: Bool { model.runningActions[host.id] != nil || model.actionReads[host.id] != nil }

    var body: some View {
        Section {
            if let ended = model.actionResults[host.id], let problem = ended.problem {
                HStack {
                    Label(problem, systemImage: "exclamationmark.triangle.fill")
                        .foregroundStyle(.red)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    Button("OK") { model.dismissActionResult(host.id) }
                }
            }
            if let sections = model.quickActions[host.id] {
                // Rows, not sections: what is below must keep its place when these come and go.
                ForEach(sections, id: \.pageId) { section in
                    switch section.content {
                    case .unavailable(let reason):
                        Text("\(section.title) not available: \(reason)")
                            .foregroundStyle(.secondary).textSelection(.enabled)
                    case .items(let items):
                        rows(items.filter { $0.group == nil })
                        groups(items)
                    }
                }
            } else {
                Text(missing).foregroundStyle(.secondary)
            }
        } header: {
            HStack {
                Text("Quick actions")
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
                .help("Refresh")
                .accessibilityLabel("Refresh the quick actions")
            }
        }
    }

    /// Why there is no list.
    private var missing: String {
        if model.statuses[host.id] == nil { return "Checking the host…" }
        if model.actionRoute(of: host) == nil { return "Not available while the host does not answer." }
        return "Reading over SSH…"
    }

    /// Many stopped containers would hide the running ones, so they are folded.
    @ViewBuilder
    private func rows(_ items: [QuickActionItem]) -> some View {
        let inactive = items.filter { !$0.isActive && !$0.actions.isEmpty }
        let others = items.filter { $0.isActive || $0.actions.isEmpty }
        let folds = inactive.count > 3 && others.contains { $0.isActive }
        ForEach(others, id: \.pageId) { row($0) }
        if folds {
            Button { showsInactive.toggle() } label: {
                HStack(spacing: 6) {
                    Text("\(inactive.count) not running")
                    FoldMark(isOpen: showsInactive)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .accessibilityValue(showsInactive ? "Shown" : "Hidden")
        }
        if !folds || showsInactive {
            ForEach(inactive, id: \.pageId) { row($0) }
        }
    }

    /// One line for each group. While it is folded, only what runs shows below it.
    private func groups(_ items: [QuickActionItem]) -> some View {
        let names = items.compactMap(\.group).reduce(into: [String]()) { if !$0.contains($1) { $0.append($1) } }
        return ForEach(names.map { "group/\($0)" }, id: \.self) { id in
            let all = items.filter { $0.group.map { "group/\($0)" } == id }
            let isOpen = openGroups.contains(id)
            Button { openGroups.formSymmetricDifference([id]) } label: {
                HStack(spacing: 6) {
                    Text(all.first?.group ?? "")
                    Text("\(all.count)").foregroundStyle(.secondary)
                    FoldMark(isOpen: isOpen)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(isOpen ? "Shown" : "Hidden")
            ForEach(all.filter { isOpen || $0.isActive }, id: \.pageId) { row($0) }
        }
    }

    private func row(_ item: QuickActionItem) -> some View {
        HStack(spacing: 8) {
            // The text below says the same.
            Image(systemName: item.isActive ? "circle.fill" : "circle")
                .font(.system(size: 8))
                .foregroundStyle(item.isActive ? Color.green : Color.secondary)
                .frame(width: 20)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(item.label)
                    .foregroundStyle(item.group != nil && item.actions.isEmpty ? .secondary : .primary)
                Text(item.detail).font(.callout).foregroundStyle(.secondary)
                // The question shows all of it.
                if let command = item.command {
                    Text(command).font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(3)
                }
            }
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            Spacer()
            ForEach(item.actions, id: \.label) { button($0) }
                .disabled(isBusy)
        }
    }

    private func button(_ action: QuickAction) -> some View {
        Button {
            if action.question == nil {
                model.run(action, on: host.id)
            } else {
                asked = AskedAction(action: action, hostId: host.id)
            }
        } label: {
            if let symbol = action.symbol {
                Image(systemName: symbol).frame(width: 16)
            } else {
                Text(action.label)
            }
        }
        .help("\(action.label) \(action.title)")
        .accessibilityLabel("\(action.label) \(action.title)")
    }
}

extension QuickAction {
    /// Only for actions with a symbol that everyone knows. Nil = show the label.
    fileprivate var symbol: String? {
        switch label {
        case "Start", "Run": "play.fill"
        case "Stop": "stop.fill"
        case "Restart": "arrow.triangle.2.circlepath"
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
/// form, because its rows can come and go.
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
            .task(id: Shown(host: host, route: model.actionRoute(of: host))) { await model.refreshActions(of: host) }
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
    @State private var selection: String?
    /// Waits for the answer to its question.
    @State private var asked: AskedAction?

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
                Form {
                    HostHeader(host: host)
                    // While the host does not answer, its agent cannot either.
                    if model.statuses[host.id]?.path.answers == true, let vitals = model.vitals[host.id] {
                        let shown = vitals.filter { !model.offersActions(for: $0, on: host.id) }
                        VitalsView(summaries: summarizeVitals(sections: shown))
                    }
                    if host.sshName != nil { QuickActionsView(host: host, asked: $asked) }
                    if host.outsideAddress != nil { SshRouteSection(host: host) }
                }
                .formStyle(.grouped)
                .modifier(QuickActionDialogs(host: host, asked: $asked))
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
        .frame(minWidth: 640, minHeight: 420)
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
