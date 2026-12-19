import AppKit
import Network
import Observation

/// The settings and the latest state of each host. The checks themselves are in the Rust core.
@MainActor @Observable
final class AppModel {
    private(set) var settings = AppSettings(tailscale: nil, hosts: [], primaryHost: nil, relay: nil)
    /// Set if the settings file cannot be read. Saving is off then, to keep the file.
    private(set) var loadError: String?
    /// By host id. No entry = still checking.
    private(set) var statuses: [String: Status] = [:]
    private(set) var publicKey: Result<String, any Error>?

    nonisolated static let folder = URL.applicationSupportDirectory.appending(path: "Pilotlight").path
    nonisolated static let sshFolder = folder + "/ssh"
    private nonisolated static let settingsFile = folder + "/settings.json"

    @ObservationIgnored private var checks: [Task<Void, Never>] = []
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
        settings = new
        restartChecks(after: .zero)
    }

    /// Forgets every state, because the old one may be wrong now. The delay joins several network
    /// changes in a row into one check.
    private func restartChecks(after delay: Duration) {
        checks.forEach { $0.cancel() }
        statuses = [:]
        let tailscale = settings.tailscale
        checks = settings.hosts.map { host in
            Task { [weak self] in
                // Tailscale may need a moment after a change, so look again soon at first.
                var pauses: [Duration] = [.seconds(2), .seconds(5), .seconds(10)]
                try? await Task.sleep(for: delay)
                while !Task.isCancelled {
                    for await (status, isFinal) in states(of: host, tailscale: tailscale) {
                        // A cancelled check must not overwrite a newer one.
                        guard !Task.isCancelled, let self else { return }
                        // A first "relayed" is better than nothing, but not than a settled state.
                        if isFinal || statuses[host.id] == nil { statuses[host.id] = status }
                    }
                    try? await Task.sleep(for: pauses.isEmpty ? .seconds(30) : pauses.removeFirst())
                }
            }
        }
    }
}

/// One check: possibly "relayed" first, then the final state.
private func states(of host: HostSettings, tailscale: String?) -> AsyncStream<(Status, isFinal: Bool)> {
    AsyncStream { continuation in
        DispatchQueue.global(qos: .utility).async {
            let listener = ProgressListener { continuation.yield(($0, isFinal: false)) }
            let status = checkHost(tailscale: tailscale, host: host, listener: listener)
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
