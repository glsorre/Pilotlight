import AppKit
import Network
import Observation
import UserNotifications

enum WakeState {
    case running(String)
    case finished(WakeResult)
}

/// How the connection to a host agent is.
struct AgentNote {
    let isConnected: Bool
    /// For the user.
    let text: String
}

/// How the last read of a host without a host agent went.
struct SshRead {
    /// When the shown values were read. Nil = none yet.
    var valuesAt: Date?
    /// Why the last read failed, for the user.
    var problem: String?
    /// In a row, up to now.
    var failures = 0
    /// Not before this time again.
    var next = Date.distantPast
}

/// What was known of a host before it is checked again. The host page still shows it, marked as such, so
/// that it does not go empty at each small network change. Nothing else counts on it.
private struct KeptState {
    let key = UUID()
    let status: Status
    let agent: AgentNote?
    let builds: [EditorBuilds]?
    let vitals: [VitalsSection]?
    let graphs: [VitalsGraph]?
    let sshRead: SshRead?
}

struct ActionResult {
    let action: QuickAction
    let result: QuickActionResult
}

/// The settings and the latest state of each host. The checks themselves are in the Rust core.
@MainActor @Observable
final class AppModel {
    private(set) var settings = AppSettings(tailscale: nil, hosts: [], primaryHost: nil, lans: [])
    /// Set if the settings file cannot be read. Saving is off then, to keep the file.
    private(set) var loadError: String?
    /// By host id. No entry = still checking.
    private(set) var statuses: [String: Status] = [:]
    /// By host id. No entry = no wake, or its result was dismissed.
    private(set) var wakes: [String: WakeState] = [:]
    /// By host id: what to show about its host agent. No entry = no agent, or not known yet.
    private(set) var agents: [String: AgentNote] = [:]
    /// By host id, only for hosts that are read over SSH. No entry = not read yet, or it does not answer.
    private(set) var sshReads: [String: SshRead] = [:]
    /// By host id: its server builds. No entry = its host agent is not connected, or they are not read yet.
    private(set) var builds: [String: [EditorBuilds]] = [:]
    /// By host id. No entry = its host agent is not connected, or has not sent any yet. Empty = the agent
    /// is too old.
    private(set) var vitals: [String: [VitalsSection]] = [:]
    /// By host id: the last minutes of `vitals`.
    private(set) var graphs: [String: [VitalsGraph]] = [:]
    /// By host id, until the new state is known, but at most `keepLimit`.
    private var kept: [String: KeptState] = [:]
    private static let keepLimit: Duration = .seconds(10)
    /// By host id: the values of `graphs`, and when the last ones came.
    @ObservationIgnored private var histories: [String: (history: VitalsHistory, last: Date)] = [:]
    /// The editors whose servers show: the one chosen in Settings. Nil = not looked at yet.
    private(set) var editors: [EditorState]?
    /// Where the editors that Pilotlight knows are on this Mac, by bundle id: the app may have another
    /// name, like Cursor's `Grok Build.app`, or be outside /Applications.
    private(set) var editorApps: [EditorApp] = AppModel.findEditorApps()
    /// The editor in Settings, with the default worked out: the first one installed.
    var editorChoice: AppChoice? {
        settings.editor ?? knownEditors().first { app in editorApps.contains { $0.bundleId == app.bundleId } }
            .map { AppChoice.app(bundleId: $0.bundleId) }
    }
    /// `Editor.id` of each editor with a reminder to update at home.
    private(set) var reminders: Set<String> = []
    /// Why a reminder could not be set.
    private(set) var reminderError: String?
    private(set) var publicKey: Result<String, any Error>?
    /// By host id: why its SSH route could not be saved.
    private(set) var routeErrors: [String: String] = [:]
    /// Id of the host whose settings to show, set by its page before it opens Settings. Settings clears it.
    var settingsHost: String?
    /// Id of the host that the main window shows next, set by the menu-bar panel. The window clears it.
    var shownHost: String?
    /// By host id: what quick actions offer, as read. No entry = not read yet, or no SSH route.
    private var readActions: [String: [QuickActionSection]] = [:]
    /// `readActions` without the buttons that Settings turned off.
    var quickActions: [String: [QuickActionSection]] {
        readActions.mapValues {
            shownQuickActions(sections: $0, terminal: settings.terminalApp, editor: editorChoice)
        }
    }
    /// By host id: when `quickActions` was read. It does not follow changes on the host.
    private(set) var actionsReadAt: [String: Date] = [:]
    /// By host id: the action that runs now. Only one at a time.
    private(set) var runningActions: [String: QuickAction] = [:]
    /// By host id: how the last action ended, until the user dismisses it.
    private(set) var actionResults: [String: ActionResult] = [:]
    /// By host id: a read of the quick actions that the user sees, so not a timed one.
    private(set) var actionReads: [String: UUID] = [:]
    /// By host id: the current read of the quick actions, seen or timed. An older one no longer counts.
    @ObservationIgnored private var currentReads: [String: UUID] = [:]
    /// By host id: the checkouts of the items that the tabs showed, as last read. Only in memory.
    private(set) var checkouts: [String: [Checkout]] = [:]
    /// By host id: the read of its checkouts that runs now. An older one no longer counts.
    @ObservationIgnored private var currentCheckoutReads: [String: UUID] = [:]
    /// Ids of the hosts whose next read also tries the checkouts that were too large.
    @ObservationIgnored private var triesLargeCheckouts: Set<String> = []
    /// By host id: the read of its vitals and server builds over SSH that runs now. An older one no longer counts.
    @ObservationIgnored private var currentSshReads: [String: UUID] = [:]
    /// By host id: when the last read of the quick actions ended, whatever its result. Timed reads count from it.
    @ObservationIgnored private var lastReads: [String: Date] = [:]
    /// Between two reads of the quick actions of a host, while the user looks.
    private static let readInterval: Duration = .seconds(15)

    /// By host id, then by the action's `item`: the titles of the tasks started here, to tell how they end.
    /// Kept, because a build can outlast the app.
    @ObservationIgnored private var startedTasks =
        UserDefaults.standard.dictionary(forKey: startedTasksKey) as? [String: [String: String]] ?? [:]
    {
        didSet { UserDefaults.standard.set(startedTasks, forKey: startedTasksKey) }
    }
    @ObservationIgnored private var taskCheck: Task<Void, Never>?
    /// By host id: the items whose actions the user used, newest first, each as section, item and project
    /// (empty = none). Kept, so that the overview still knows them after a restart.
    private var used =
        UserDefaults.standard.dictionary(forKey: usedItemsKey) as? [String: [[String]]] ?? [:]
    {
        didSet { UserDefaults.standard.set(used, forKey: usedItemsKey) }
    }
    /// The overview shows a few. The others give the projects their order.
    private static let usedKept = 50

    nonisolated static let folder = URL.applicationSupportDirectory.appending(path: "Pilotlight").path
    nonisolated static let sshFolder = folder + "/ssh"
    private nonisolated static let settingsFile = folder + "/settings.json"

    /// Hosts whose current check has finished once.
    private var checkedHosts: Set<String> = []
    /// Nil = not checked yet.
    private var anyRelayIsOnLan: Bool?

    /// `warnings` follows it.
    var mainWindowInFront = false
    /// The menu-bar panel is open. Quick actions are read over SSH only while it or the main window is.
    @ObservationIgnored var panelIsOpen = false
    @ObservationIgnored private var wakeRuns: [String: WakeRun] = [:]
    @ObservationIgnored private var checks: [String: Task<Void, Never>] = [:]
    /// By host id. They remember the sleep notices, so they stay until the host's settings change.
    @ObservationIgnored private var watches: [String: HostWatch] = [:]
    /// By host id: the connection to its host agent. An older one no longer counts.
    @ObservationIgnored private var links: [String: UUID] = [:]
    @ObservationIgnored private var relayCheck: Task<Void, Never>?
    @ObservationIgnored private var editorCheck: Task<Void, Never>?
    /// It remembers the reminders, and when it last asked for updates.
    @ObservationIgnored private let editorWatch = EditorWatch(stateFile: AppModel.folder + "/state.json")
    @ObservationIgnored private let network = NWPathMonitor()

    var primaryHost: HostSettings? {
        settings.hosts.first { $0.id == settings.primaryHost } ?? settings.hosts.first
    }

    var primaryStatus: Status? { primaryHost.flatMap { statuses[$0.id] } }

    private var relays: [RelaySettings] { settings.lans.compactMap(\.relay) }

    /// On any of the home LANs. Nil = still checking. False = nothing at home answers over the LAN, so most
    /// likely away.
    private var isHome: Bool? {
        if anyRelayIsOnLan == true || onHomeLan(paths: statuses.values.map(\.path)) { return true }
        let allChecked = settings.hosts.allSatisfy { checkedHosts.contains($0.id) }
        return allChecked && (relays.isEmpty || anyRelayIsOnLan != nil) ? false : nil
    }

    /// Only while away, and only once the host agents had time to answer.
    var warnings: [UpdateWarning] {
        let connecting = settings.hosts.contains {
            if readsOverSsh(host: $0) {
                // Without the main window in front, nothing is read, so there is nothing to wait for.
                return mainWindowInFront && actionRoute(of: $0) != nil && sshReads[$0.id] == nil
            }
            return $0.agentPort != nil && statuses[$0.id]?.path.isTailscale == true && agents[$0.id] == nil
        }
        guard let editors, isHome == false, !connecting else { return [] }
        let hosts = settings.hosts.map { HostBuilds(host: $0.name, builds: builds[$0.id]) }
        return updateWarnings(editors: editors, hosts: hosts)
    }

    /// The servers on this host of the editor chosen in Settings, compared with that editor on this Mac.
    func vsCodeLines(for host: HostSettings) -> [ServerLine] {
        guard let editors, shownStatus(of: host.id) != nil else { return [] }
        return serverLines(
            editors: editors.map(\.editor), builds: builds[host.id] ?? kept[host.id]?.builds, choice: settings.editor,
            overSsh: readsOverSsh(host: host)
        )
    }

    /// For the host page: also what may be old while the host is checked again. `statuses` has only what
    /// is known now.
    func shownStatus(of id: String) -> Status? { statuses[id] ?? kept[id]?.status }
    func shownAgent(of id: String) -> AgentNote? { agents[id] ?? kept[id]?.agent }
    func shownSshRead(of id: String) -> SshRead? { sshReads[id] ?? kept[id]?.sshRead }
    func shownVitals(of id: String) -> [VitalsSection]? { vitals[id] ?? kept[id]?.vitals }
    /// Without what quick actions already list. Nil = the host does not answer, or its agent sent nothing.
    func vitalsSummaries(of id: String) -> [VitalsSummary]? {
        guard shownStatus(of: id)?.path.answers == true, let vitals = shownVitals(of: id) else { return nil }
        return summarizeVitals(sections: vitals.filter { !offersActions(for: $0, on: id) })
    }

    func shownGraphs(of id: String) -> [VitalsGraph] { graphs[id] ?? kept[id]?.graphs ?? [] }

    init() {
        do {
            settings = try loadSettings(path: Self.settingsFile)
        } catch {
            loadError = message(of: error)
        }
        reminders = Set(editorWatch.reminders())
        Task {
            publicKey = await inBackground { try ensureSshKey(folder: Self.sshFolder) }
        }
        followTasks()
        // Also calls once at the start, which begins the first checks.
        network.pathUpdateHandler = { [weak self] _ in
            Task { @MainActor in self?.restartChecks(after: .seconds(1)) }
        }
        network.start(queue: .main)
        NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification, object: nil, queue: .main
        ) { [weak self] _ in
            Task { @MainActor in self?.restartChecks(after: .seconds(1)) }
        }
    }

    func save(_ new: AppSettings) throws {
        try saveSettings(path: Self.settingsFile, settings: new)
        let before = settings.hosts
        // A notice belongs to the machine it came from.
        for old in settings.hosts where !new.hosts.contains(where: { $0.id == old.id && $0.sameAgent(as: old) }) {
            watches.removeValue(forKey: old.id)?.stop()
        }
        settings = new
        let changed = before.filter { !new.hosts.contains($0) }.map(\.id)
        for id in wakes.keys where !new.hosts.contains(where: { $0.id == id }) { endWake(id) }
        restartChecks(after: .zero)
        // It may be another machine now.
        for id in changed {
            kept[id] = nil
            histories[id] = nil
            forgetActions(of: id)
        }
    }

    /// Nil = automatic. Only what goes over SSH uses the route, so the checks and connections go on.
    func setSshRoute(_ route: SshRoute?, of id: String) {
        routeErrors[id] = change(id) { $0.sshRoute = route }
        // The new route may work.
        sshReads[id]?.next = .distantPast
    }

    /// Saves one change to a host right away. Returns why it could not be saved.
    private func change(_ id: String, _ edit: (inout HostSettings) -> Void) -> String? {
        var new = settings
        guard let i = new.hosts.firstIndex(where: { $0.id == id }) else { return nil }
        edit(&new.hosts[i])
        do {
            try saveSettings(path: Self.settingsFile, settings: new)
            settings = new
            return nil
        } catch {
            return message(of: error)
        }
    }

    /// What the menu-bar panel shows of the quick actions. Nil = not read yet, or no SSH route.
    func panel(of host: HostSettings) -> HostPanel? {
        quickActions[host.id].map {
            quickActionPanel(
                sections: $0, used: usedItems(on: host.id), terminal: settings.terminalApp, editor: editorChoice
            )
        }
    }

    /// What the user used on this host, newest first.
    func usedItems(on id: String) -> [UsedItem] {
        (used[id] ?? []).filter { $0.count == 3 }.map {
            UsedItem(section: $0[0], item: $0[1], project: $0[2].isEmpty ? nil : $0[2])
        }
    }

    /// `order`: `usedItems` from when the user opened the overview. Nil = not read yet, or no SSH route.
    func overview(of host: HostSettings, order: [UsedItem]) -> Overview? {
        quickActions[host.id].map {
            quickActionOverview(sections: $0, used: usedItems(on: host.id), order: order)
        }
    }

    /// Before the action runs: its item may be gone after it.
    private func noteUse(of action: QuickAction, on id: String) {
        let section = (quickActions[id] ?? []).first { $0.title == action.section }
        guard case .items(let items)? = section?.content, let item = items.first(where: { $0.id == action.item })
        else { return }
        let new = usedItem(section: action.section, item: item)
        let others = usedItems(on: id).filter { $0.section != new.section || $0.item != new.item }
        used[id] = ([new] + others).prefix(Self.usedKept).map { [$0.section, $0.item, $0.project ?? ""] }
    }

    /// Nil = quick actions are unavailable: the host does not answer, or that is not known yet.
    func actionRoute(of host: HostSettings) -> SshRoute? {
        quickActionRoute(host: host, path: statuses[host.id]?.path)
    }

    /// Then the vitals need not show the same things again.
    func offersActions(for section: VitalsSection, on id: String) -> Bool {
        (quickActions[id] ?? []).contains {
            guard $0.title == section.title, case .items = $0.content else { return false }
            return true
        }
    }

    private func forgetActions(of id: String) {
        readActions[id] = nil
        actionsReadAt[id] = nil
        actionReads[id] = nil
        currentReads[id] = nil
        checkouts[id] = nil
        currentCheckoutReads[id] = nil
    }

    /// Over SSH, so only when the user looks and after an action. A timed read shows no progress, and
    /// if it fails, the last list stays with the time it was read.
    func refreshActions(of host: HostSettings, timed: Bool = false) async {
        guard host.sshName != nil, let route = actionRoute(of: host) else {
            // While the host is checked again, the last list stays, without its buttons.
            if host.sshName == nil || statuses[host.id] != nil { forgetActions(of: host.id) }
            return
        }
        let read = UUID()
        currentReads[host.id] = read
        if !timed { actionReads[host.id] = read }
        let result = await inBackground {
            readQuickActions(sshFolder: Self.sshFolder, host: host, route: route)
        }
        guard currentReads[host.id] == read else { return }
        currentReads[host.id] = nil
        actionReads[host.id] = nil
        lastReads[host.id] = .now
        let sections = try? result.get()
        // Without a connection, each section says so.
        let failed = (sections ?? []).allSatisfy {
            if case .unavailable = $0.content { true } else { false }
        }
        if timed, failed, readActions[host.id] != nil { return }
        readActions[host.id] = sections
        actionsReadAt[host.id] = .now
    }

    /// For when the user opens a tab with checkouts or refreshes it: the next read tries them once more.
    func tryLargeCheckouts(on id: String) { triesLargeCheckouts.insert(id) }

    /// Over SSH, after each read of the quick actions, so that these never wait for a large repository.
    /// Only while the user looks. If it fails, the last lines stay. `projects`: that of each item shown.
    func refreshCheckouts(of host: HostSettings, projects: [Project]) async {
        guard let route = actionRoute(of: host), quickActions[host.id] != nil else { return }
        let triesLarge = triesLargeCheckouts.contains(host.id)
        // One that takes longer than the time between two reads must still come to its end.
        if currentCheckoutReads[host.id] != nil, !triesLarge { return }
        triesLargeCheckouts.remove(host.id)
        let read = UUID()
        currentCheckoutReads[host.id] = read
        let tooLarge = triesLarge ? [] : (checkouts[host.id] ?? []).filter(\.isTooLarge).map(\.folder)
        let result = await inBackground {
            readCheckouts(
                sshFolder: Self.sshFolder, host: host, route: route, projects: projects, tooLarge: tooLarge)
        }
        guard currentCheckoutReads[host.id] == read else { return }
        currentCheckoutReads[host.id] = nil
        if let found = try? result.get() {
            // Those of other tabs stay, so that their rows do not change height when the user goes back.
            let asked = Set(projects.flatMap { [$0.folder, $0.worktreeFolder].compactMap { $0 } })
            checkouts[host.id] = (checkouts[host.id] ?? []).filter { !asked.contains($0.folder) } + found
        } else if triesLarge {
            triesLargeCheckouts.insert(host.id)
        }
    }

    /// Reads the vitals and server builds of the hosts without a host agent, 15 seconds after its
    /// last read, until cancelled. Only for while the main window is in front.
    func readHostsOverSsh() async {
        while !Task.isCancelled {
            for host in settings.hosts where readsOverSsh(host: host) && currentSshReads[host.id] == nil {
                guard let route = actionRoute(of: host), (sshReads[host.id]?.next ?? .distantPast) <= .now else {
                    continue
                }
                Task { await readOverSsh(host, route) }
            }
            // Often, so that a host that answers again is read soon.
            try? await Task.sleep(for: .seconds(1))
        }
    }

    /// If it fails, the last values stay, with the time they were read.
    private func readOverSsh(_ host: HostSettings, _ route: SshRoute) async {
        let read = UUID()
        currentSshReads[host.id] = read
        let result = await inBackground {
            try readHostOverSsh(sshFolder: Self.sshFolder, host: host, route: route)
        }
        guard currentSshReads[host.id] == read else { return }
        currentSshReads[host.id] = nil
        switch result {
        case .success(let report):
            builds[host.id] = report.builds
            vitals[host.id] = report.vitals
            graphs[host.id] = history(of: host.id, longestGap: 45).add(sections: report.vitals)
            sshReads[host.id] = SshRead(valuesAt: .now, next: .now + 15)
            kept[host.id] = nil
        case .failure(let error):
            var failed = shownSshRead(of: host.id) ?? SshRead()
            failed.problem = message(of: error)
            failed.failures += 1
            // Less and less often, up to 10 minutes: a host can lock out a Mac whose logins keep failing.
            failed.next = .now + min(60 * pow(2, Double(failed.failures - 1)), 600)
            sshReads[host.id] = failed
        }
    }

    /// The host does not answer now.
    private func forgetSshRead(of id: String) {
        builds[id] = nil
        vitals[id] = nil
        graphs[id] = nil
        sshReads[id] = nil
        currentSshReads[id] = nil
    }

    /// Reads the quick actions of `hosts` again, each `readInterval` after its last read, until cancelled.
    /// Not while `isVisible` is false, nor while a read or an action runs on the host, nor while
    /// `isAsking` about it: the list would change under the question.
    func readActionsAgain(
        of hosts: @escaping () -> [HostSettings],
        isVisible: @escaping () -> Bool,
        isAsking: @escaping (String) -> Bool
    ) async {
        // First the read that the view starts itself.
        var wait = Self.readInterval
        while true {
            try? await Task.sleep(for: max(wait, .seconds(1)))
            if Task.isCancelled { return }
            wait = Self.readInterval
            if isVisible() {
                for host in hosts() where host.sshName != nil && actionRoute(of: host) != nil {
                    guard currentReads[host.id] == nil, runningActions[host.id] == nil, !isAsking(host.id) else {
                        continue
                    }
                    let since = (lastReads[host.id] ?? .distantPast).distance(to: .now)
                    let due = Self.readInterval - .seconds(since)
                    if due > .zero {
                        wait = min(wait, due)
                    } else {
                        Task { await refreshActions(of: host, timed: true) }
                    }
                }
            }
        }
    }

    /// Runs it once, then reads the real state, whatever the result.
    func run(_ action: QuickAction, on id: String) {
        // Its settings and its route may have changed while the question was open.
        guard runningActions[id] == nil, let host = settings.hosts.first(where: { $0.id == id }) else { return }
        guard let route = actionRoute(of: host) else {
            actionResults[id] = ActionResult(action: action, result: .failed(noRoute(id)))
            return
        }
        actionResults[id] = nil
        runningActions[id] = action
        noteUse(of: action, on: id)
        Task {
            let result = await inBackground {
                runQuickAction(sshFolder: Self.sshFolder, host: host, route: route, action: action)
            }
            if let result = try? result.get(), result != .done, result != .started {
                let ended = ActionResult(action: action, result: result)
                if ended.text != nil { closeLogs() }
                actionResults[id] = ended
            }
            if case .success(.started) = result {
                follow(action, on: id)
                Task { try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) }
            }
            runningActions[id] = nil
            await refreshActions(of: settings.hosts.first { $0.id == id } ?? host)
            // The connection was lost, but the task runs.
            if case .success(.unknown) = result, action.command != nil, isActive(action.item, on: id) {
                follow(action, on: id)
            }
        }
    }

    /// For actions that open something on the Mac, such as a terminal in a container. Changes nothing on
    /// the host, so the list is not read again afterwards.
    func open(_ action: QuickAction, on id: String) {
        guard runningActions[id] == nil, let host = settings.hosts.first(where: { $0.id == id }) else { return }
        guard let route = actionRoute(of: host) else {
            actionResults[id] = ActionResult(action: action, result: .failed(noRoute(id)))
            return
        }
        actionResults[id] = nil
        runningActions[id] = action
        noteUse(of: action, on: id)
        Task {
            let opening = await inBackground {
                try openQuickAction(sshFolder: Self.sshFolder, host: host, route: route, action: action)
            }
            runningActions[id] = nil
            let problem: String?
            switch opening {
            case .success(.link(let link)):
                if let url = URL(string: link), NSWorkspace.shared.urlForApplication(toOpen: url) != nil {
                    problem = NSWorkspace.shared.open(url) ? nil : "The editor did not open."
                } else {
                    problem = "The editor is not installed. Choose another in Settings > General."
                }
            case .success(.terminal(let command)):
                problem = await Terminal.open(command, in: settings.terminalApp)
            case .failure(let error):
                problem = message(of: error)
            }
            if let problem {
                actionResults[id] = ActionResult(action: action, result: .failed(problem))
            }
        }
    }

    private func noRoute(_ id: String) -> String {
        statuses[id] == nil ? "The host is being checked. Try again in a moment." : "The host does not answer."
    }

    private func isActive(_ item: String, on id: String) -> Bool {
        (quickActions[id] ?? []).contains {
            guard case .items(let items) = $0.content else { return false }
            return items.contains { $0.id == item && $0.isActive }
        }
    }

    /// To tell the user how this task ends.
    private func follow(_ action: QuickAction, on id: String) {
        startedTasks[id, default: [:]][action.item] = action.title
        followTasks()
    }

    /// Over SSH, but only while a task runs that was started here. While its host does not answer, it waits.
    private func followTasks() {
        guard taskCheck == nil, !startedTasks.isEmpty else { return }
        taskCheck = Task {
            var pause = 15
            while !startedTasks.isEmpty {
                try? await Task.sleep(for: .seconds(pause))
                // A dev server can run for days.
                pause = min(pause + 5, 60)
                for (id, tasks) in startedTasks {
                    guard let host = settings.hosts.first(where: { $0.id == id }), host.sshName != nil else {
                        // With broken settings, the host may still be there.
                        if loadError == nil { startedTasks[id] = nil }
                        continue
                    }
                    guard let route = actionRoute(of: host) else { continue }
                    let items = Array(tasks.keys)
                    let read = await inBackground {
                        try readTaskEnds(sshFolder: Self.sshFolder, host: host, route: route, items: items)
                    }
                    guard let ends = try? read.get(), !ends.isEmpty else { continue }
                    for end in ends {
                        startedTasks[id]?[end.item] = nil
                        if let message = end.message { notify("\(tasks[end.item] ?? "Task") on \(host.name)", message) }
                    }
                    if startedTasks[id]?.isEmpty == true { startedTasks[id] = nil }
                    if mainWindowInFront || panelIsOpen, quickActions[id] != nil { await refreshActions(of: host) }
                }
            }
            taskCheck = nil
        }
    }

    func dismissActionResult(_ id: String) { actionResults[id] = nil }

    /// Only one log is open at a time, across all hosts. Errors stay.
    func closeLogs() { actionResults = actionResults.filter { $0.value.text == nil } }

    func wake(_ host: HostSettings) {
        endWake(host.id)
        let run = WakeRun()
        wakeRuns[host.id] = run
        Task { try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) }
        Task {
            for await state in states(of: run, host: host, settings: settings) {
                // Cancelled, and maybe started again.
                guard wakeRuns[host.id] === run else { return }
                wakes[host.id] = state
                guard case .finished(let result) = state else { continue }
                wakeRuns[host.id] = nil
                if !mainWindowInFront { notify(host.name, result.message) }
                // Its settings may have changed during the wake.
                if let host = settings.hosts.first(where: { $0.id == host.id }) {
                    // It is most likely wrong after a wake.
                    kept[host.id] = nil
                    restartCheck(of: host, after: .zero)
                }
            }
        }
    }

    /// A reminder that macOS does not show would be lost without a word, so it needs the permission.
    func remindAtHome(_ editorId: String) {
        Task {
            let center = UNUserNotificationCenter.current()
            let allowed = (try? await center.requestAuthorization(options: [.alert, .sound])) ?? false
            if allowed {
                setReminder(editorId, on: true)
            } else {
                reminderError = "Allow notifications for Pilotlight in System Settings to get a reminder."
            }
        }
    }

    func cancelReminder(_ editorId: String) { setReminder(editorId, on: false) }

    private func setReminder(_ editorId: String, on: Bool) {
        do {
            try editorWatch.setReminder(editorId: editorId, on: on)
            reminderError = nil
        } catch {
            reminderError = message(of: error)
        }
        reminders = Set(editorWatch.reminders())
    }

    /// Cancels a running wake, or dismisses its result.
    func endWake(_ id: String) {
        wakeRuns.removeValue(forKey: id)?.cancel()
        wakes[id] = nil
    }

    /// Before the state of a host is cleared. If it is not known now, what was kept earlier stays, with
    /// its own limit: several changes in a row must not keep it longer.
    private func keep(_ id: String) {
        guard let status = statuses[id] else { return }
        let old = kept[id]
        let state = KeptState(
            status: status, agent: agents[id] ?? old?.agent, builds: builds[id] ?? old?.builds,
            vitals: vitals[id] ?? old?.vitals, graphs: graphs[id] ?? old?.graphs,
            sshRead: sshReads[id] ?? old?.sshRead)
        kept[id] = state
        Task {
            try? await Task.sleep(for: Self.keepLimit)
            guard kept[id]?.key == state.key else { return }
            kept[id] = nil
            if statuses[id] == nil { forgetActions(of: id) }
        }
    }

    /// The delay joins several network changes in a row into one check.
    private func restartChecks(after delay: Duration) {
        checks.values.forEach { $0.cancel() }
        checks = [:]
        settings.hosts.forEach { keep($0.id) }
        statuses = [:]
        checkedHosts = []
        // The connections may be dead now, without a sign of it.
        links = [:]
        agents = [:]
        builds = [:]
        vitals = [:]
        graphs = [:]
        sshReads = [:]
        currentSshReads = [:]
        watches.values.forEach { $0.stop() }
        settings.hosts.forEach { restartCheck(of: $0, after: delay) }
        restartRelayCheck(after: delay)
        restartEditorCheck(after: delay)
    }

    /// Only to know whether the Mac is home: all hosts may be asleep.
    private func restartRelayCheck(after delay: Duration) {
        relayCheck?.cancel()
        anyRelayIsOnLan = nil
        let relays = self.relays
        guard !relays.isEmpty else { return }
        let tailscale = settings.tailscale
        relayCheck = Task { [weak self] in
            var pauses = firstPauses
            try? await Task.sleep(for: delay)
            while !Task.isCancelled {
                let result = await inBackground { anyRelayOnLan(tailscale: tailscale, relays: relays) }
                guard !Task.isCancelled, let self else { return }
                anyRelayIsOnLan = (try? result.get()) ?? false
                try? await Task.sleep(for: pauses.isEmpty ? .seconds(30) : pauses.removeFirst())
            }
        }
    }

    /// Notices an editor update within 30 seconds. The core decides when to ask the update server.
    private func restartEditorCheck(after delay: Duration) {
        editorCheck?.cancel()
        let watch = editorWatch
        editorCheck = Task { [weak self] in
            var networkChanged = true
            try? await Task.sleep(for: delay)
            while !Task.isCancelled {
                let changed = networkChanged
                networkChanged = false
                let atHome = self?.isHome == true
                // Also notices an editor that was installed, moved or removed.
                let apps = Self.findEditorApps()
                let choice = self?.settings.editor
                let look = try? await inBackground {
                    watch.look(networkChanged: changed, isHome: atHome, apps: apps, choice: choice)
                }.get()
                // Also if this check was cancelled: their reminders are already gone.
                look?.notices.forEach { notify($0.title, $0.text) }
                guard !Task.isCancelled, let self else { return }
                editorApps = apps
                editors = look?.editors
                reminders = Set(watch.reminders())
                try? await Task.sleep(for: .seconds(30))
            }
        }
    }

    /// Forgets the state by default, because the old one may be wrong now.
    private func restartCheck(of host: HostSettings, after delay: Duration, keepState: Bool = false) {
        checks[host.id]?.cancel()
        if !keepState {
            statuses[host.id] = nil
            checkedHosts.remove(host.id)
        }
        let watch = watches[host.id] ?? HostWatch()
        watches[host.id] = watch
        let tailscale = settings.tailscale
        checks[host.id] = Task { [weak self] in
            var pauses = firstPauses
            try? await Task.sleep(for: delay)
            while !Task.isCancelled {
                for await (status, isFinal) in states(of: host, watch: watch, tailscale: tailscale) {
                    // A cancelled check must not overwrite a newer one.
                    guard !Task.isCancelled, let self else { return }
                    // A first "relayed" is better than nothing, but not than a settled state.
                    if isFinal || statuses[host.id] == nil { statuses[host.id] = status }
                    if isFinal {
                        checkedHosts.insert(host.id)
                        dropOldResult(host.id, status)
                        if readsOverSsh(host: host) {
                            if !status.path.answers {
                                forgetSshRead(of: host.id)
                                kept[host.id] = nil
                            }
                        } else if !status.path.isTailscale || host.agentPort == nil {
                            // Its agent will not send anything new.
                            kept[host.id] = nil
                        }
                        // Its settings may have changed since the check began.
                        if readActions[host.id] != nil,
                            let now = settings.hosts.first(where: { $0.id == host.id }), actionRoute(of: now) == nil
                        {
                            forgetActions(of: host.id)
                        }
                        if status.path.isTailscale { followAgent(of: host, watch) }
                    }
                }
                try? await Task.sleep(for: pauses.isEmpty ? .seconds(30) : pauses.removeFirst())
            }
        }
    }

    /// Does nothing if there is no agent, or already a connection to it.
    private func followAgent(of host: HostSettings, _ watch: HostWatch) {
        guard host.agentPort != nil, links[host.id] == nil else { return }
        let link = UUID()
        links[host.id] = link
        Task {
            for await state in agentStates(of: host, watch: watch) {
                guard links[host.id] == link else { return }
                switch state {
                case .connected:
                    agents[host.id] = AgentNote(isConnected: true, text: "connected")
                case .builds(let found):
                    builds[host.id] = found
                case .vitals(let sections):
                    vitals[host.id] = sections
                    graphs[host.id] = history(of: host.id).add(sections: sections)
                    // The builds can come a moment later.
                    if builds[host.id] != nil { kept[host.id] = nil }
                case .ended(let end):
                    links[host.id] = nil
                    // It may be back in a moment. If it sent nothing this time, it is not.
                    if end.checkNow, vitals[host.id] != nil { keep(host.id) } else { kept[host.id] = nil }
                    builds[host.id] = nil
                    vitals[host.id] = nil
                    graphs[host.id] = nil
                    agents[host.id] = AgentNote(isConnected: false, text: end.message)
                    // The host goes to sleep, or its network is gone. One second later it no longer answers.
                    if end.checkNow { restartCheck(of: host, after: .seconds(1), keepState: true) }
                }
            }
        }
    }

    /// The graphs go on after a short gap. After a longer one, in seconds, a line across it would be wrong.
    private func history(of id: String, longestGap: TimeInterval = 20) -> VitalsHistory {
        var current = histories[id] ?? (history: VitalsHistory(), last: Date.now)
        if current.last.distance(to: .now) > longestGap { current.history = VitalsHistory() }
        current.last = .now
        histories[id] = current
        return current.history
    }

    /// A wake result that no longer matches the host's state would mislead.
    private func dropOldResult(_ id: String, _ status: Status) {
        if case .finished(let result) = wakes[id], (result.outcome == .up) != status.path.answers {
            wakes[id] = nil
        }
    }
}

private let startedTasksKey = "startedTasks"
private let usedItemsKey = "usedItems"

/// Tailscale may need a moment after a change, so look again soon at first.
private let firstPauses: [Duration] = [.seconds(2), .seconds(5), .seconds(10)]

/// Shows nothing if the user does not allow notifications.
private func notify(_ title: String, _ text: String) {
    let content = UNMutableNotificationContent()
    content.title = title
    content.body = text
    content.sound = .default
    let request = UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil)
    UNUserNotificationCenter.current().add(request)
}

/// One wake: progress texts, then the result.
private func states(of run: WakeRun, host: HostSettings, settings: AppSettings) -> AsyncStream<WakeState> {
    AsyncStream { continuation in
        DispatchQueue.global(qos: .userInitiated).async {
            let listener = WakeProgressListener { continuation.yield(.running($0)) }
            let result = run.run(
                settings: settings, hostId: host.id, sshFolder: AppModel.sshFolder, listener: listener)
            continuation.yield(.finished(result))
            continuation.finish()
        }
    }
}

final class WakeProgressListener: WakeListener {
    private let report: @Sendable (String) -> Void
    init(_ report: @escaping @Sendable (String) -> Void) { self.report = report }
    func onProgress(text: String) { report(text) }
}

/// One check: possibly "relayed" first, then the final state.
private func states(
    of host: HostSettings, watch: HostWatch, tailscale: String?
) -> AsyncStream<(Status, isFinal: Bool)> {
    AsyncStream { continuation in
        DispatchQueue.global(qos: .utility).async {
            let listener = ProgressListener { continuation.yield(($0, isFinal: false)) }
            let status = watch.check(tailscale: tailscale, host: host, listener: listener)
            continuation.yield((status, isFinal: true))
            continuation.finish()
        }
    }
}

final class ProgressListener: CheckListener {
    private let report: @Sendable (Status) -> Void
    init(_ report: @escaping @Sendable (Status) -> Void) { self.report = report }
    func onProgress(status: Status) { report(status) }
}

private enum AgentState {
    case connected
    case builds([EditorBuilds])
    case vitals([VitalsSection])
    case ended(AgentEnd)
}

/// One connection to a host agent. It can last for days, so it gets its own thread.
private func agentStates(of host: HostSettings, watch: HostWatch) -> AsyncStream<AgentState> {
    AsyncStream { continuation in
        Thread.detachNewThread {
            let listener = AgentConnectionListener { continuation.yield($0) }
            continuation.yield(.ended(watch.follow(host: host, listener: listener)))
            continuation.finish()
        }
    }
}

private final class AgentConnectionListener: AgentListener {
    private let report: @Sendable (AgentState) -> Void
    init(_ report: @escaping @Sendable (AgentState) -> Void) { self.report = report }
    func onConnected() { report(.connected) }
    func onBuilds(builds: [EditorBuilds]) { report(.builds(builds)) }
    func onVitals(sections: [VitalsSection]) { report(.vitals(sections)) }
}

extension HostSettings {
    fileprivate func sameAgent(as other: HostSettings) -> Bool {
        tailnetName == other.tailnetName && agentPort == other.agentPort
    }
}

/// The Rust calls block, and Swift's own threads are too few to block.
func inBackground<T: Sendable>(
    _ work: @escaping @Sendable () throws -> T
) async -> Result<T, any Error> {
    await withCheckedContinuation { continuation in
        DispatchQueue.global(qos: .userInitiated).async {
            continuation.resume(returning: Result { try work() })
        }
    }
}

func message(of error: any Error) -> String {
    if case let CoreError.Failed(message) = error { return message }
    return error.localizedDescription
}

/// The editors that Pilotlight knows, in the order of Settings. Here, `editors` is a property of the model.
private func knownEditors() -> [KnownApp] { editors() }

extension AppModel {
    /// Every copy of each editor that Launch Services knows, by bundle id.
    nonisolated fileprivate static func findEditorApps() -> [EditorApp] {
        knownEditors().flatMap { editor in
            NSWorkspace.shared.urlsForApplications(withBundleIdentifier: editor.bundleId).map {
                EditorApp(bundleId: editor.bundleId, path: $0.path)
            }
        }
    }
}
