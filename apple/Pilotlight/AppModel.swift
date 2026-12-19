import AppKit
import Network
import Observation
import UserNotifications

enum WakeState {
    case running(String)
    case finished(WakeResult)
}

/// The settings and the latest state of each host. The checks themselves are in the Rust core.
@MainActor @Observable
final class AppModel {
    private(set) var settings = AppSettings(tailscale: nil, hosts: [], primaryHost: nil, relay: nil)
    /// Set if the settings file cannot be read. Saving is off then, to keep the file.
    private(set) var loadError: String?
    /// By host id. No entry = still checking.
    private(set) var statuses: [String: Status] = [:]
    /// By host id. No entry = no wake, or its result was dismissed.
    private(set) var wakes: [String: WakeState] = [:]
    /// By host id: what to show about its host agent. No entry = no agent, or not known yet.
    private(set) var agents: [String: String] = [:]
    private(set) var publicKey: Result<String, any Error>?

    nonisolated static let folder = URL.applicationSupportDirectory.appending(path: "Pilotlight").path
    nonisolated static let sshFolder = folder + "/ssh"
    private nonisolated static let settingsFile = folder + "/settings.json"

    @ObservationIgnored var mainWindowInFront = false
    @ObservationIgnored private var wakeRuns: [String: WakeRun] = [:]
    @ObservationIgnored private var checks: [String: Task<Void, Never>] = [:]
    /// By host id. They remember the sleep notices, so they stay until the host's settings change.
    @ObservationIgnored private var watches: [String: HostWatch] = [:]
    /// By host id: the connection to its host agent. An older one no longer counts.
    @ObservationIgnored private var links: [String: UUID] = [:]
    @ObservationIgnored private let network = NWPathMonitor()

    var primaryHost: HostSettings? {
        settings.hosts.first { $0.id == settings.primaryHost } ?? settings.hosts.first
    }

    var primaryStatus: Status? { primaryHost.flatMap { statuses[$0.id] } }

    init() {
        do {
            settings = try loadSettings(path: Self.settingsFile)
        } catch {
            loadError = message(of: error)
        }
        Task {
            publicKey = await inBackground { try ensureSshKey(folder: Self.sshFolder) }
        }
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
        // A notice belongs to the machine it came from.
        for old in settings.hosts where !new.hosts.contains(where: { $0.id == old.id && $0.sameAgent(as: old) }) {
            watches.removeValue(forKey: old.id)?.stop()
        }
        settings = new
        for id in wakes.keys where !new.hosts.contains(where: { $0.id == id }) { endWake(id) }
        restartChecks(after: .zero)
    }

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
                    restartCheck(of: host, after: .zero)
                }
            }
        }
    }

    /// Cancels a running wake, or dismisses its result.
    func endWake(_ id: String) {
        wakeRuns.removeValue(forKey: id)?.cancel()
        wakes[id] = nil
    }

    /// The delay joins several network changes in a row into one check.
    private func restartChecks(after delay: Duration) {
        checks.values.forEach { $0.cancel() }
        checks = [:]
        statuses = [:]
        // The connections may be dead now, without a sign of it.
        links = [:]
        agents = [:]
        watches.values.forEach { $0.stop() }
        settings.hosts.forEach { restartCheck(of: $0, after: delay) }
    }

    /// Forgets the state by default, because the old one may be wrong now.
    private func restartCheck(of host: HostSettings, after delay: Duration, keepState: Bool = false) {
        checks[host.id]?.cancel()
        if !keepState { statuses[host.id] = nil }
        let watch = watches[host.id] ?? HostWatch()
        watches[host.id] = watch
        let tailscale = settings.tailscale
        checks[host.id] = Task { [weak self] in
            // Tailscale may need a moment after a change, so look again soon at first.
            var pauses: [Duration] = [.seconds(2), .seconds(5), .seconds(10)]
            try? await Task.sleep(for: delay)
            while !Task.isCancelled {
                for await (status, isFinal) in states(of: host, watch: watch, tailscale: tailscale) {
                    // A cancelled check must not overwrite a newer one.
                    guard !Task.isCancelled, let self else { return }
                    // A first "relayed" is better than nothing, but not than a settled state.
                    if isFinal || statuses[host.id] == nil { statuses[host.id] = status }
                    if isFinal {
                        dropOldResult(host.id, status)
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
                    agents[host.id] = "Host agent: connected"
                case .ended(let end):
                    links[host.id] = nil
                    agents[host.id] = end.message
                    // The host goes to sleep, or its network is gone. One second later it no longer answers.
                    if end.checkNow { restartCheck(of: host, after: .seconds(1), keepState: true) }
                }
            }
        }
    }

    /// A wake result that no longer matches the host's state would mislead.
    private func dropOldResult(_ id: String, _ status: Status) {
        if case .finished(let result) = wakes[id], (result.outcome == .up) != status.path.answers {
            wakes[id] = nil
        }
    }
}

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
    case ended(AgentEnd)
}

/// One connection to a host agent. It can last for days, so it gets its own thread.
private func agentStates(of host: HostSettings, watch: HostWatch) -> AsyncStream<AgentState> {
    AsyncStream { continuation in
        Thread.detachNewThread {
            let listener = AgentConnectionListener { continuation.yield(.connected) }
            continuation.yield(.ended(watch.follow(host: host, listener: listener)))
            continuation.finish()
        }
    }
}

final class AgentConnectionListener: AgentListener {
    private let report: @Sendable () -> Void
    init(_ report: @escaping @Sendable () -> Void) { self.report = report }
    func onConnected() { report() }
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
