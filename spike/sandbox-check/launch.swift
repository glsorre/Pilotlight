// Issue #56: can a sandboxed app open a terminal app with a command, or a link in VS Code?
// launch.sh runs these steps. Throwaway.
import AppKit

func launch(_ a: [String]) {
    guard sandboxed else { return report("launch", false, "only runs in the sandbox") }
    switch a.first {
    case "default":
        // The app that macOS uses for ssh:// links.
        let app = NSWorkspace.shared.urlForApplication(toOpen: URL(string: "ssh://example")!)
        report("default for ssh://", app != nil, app?.path ?? "none")
    case "app" where a.count >= 2:
        // Starts the app with arguments, like `open -na APP --args ...`.
        let config = NSWorkspace.OpenConfiguration()
        config.arguments = Array(a.dropFirst(2))
        config.createsNewApplicationInstance = true
        waitFor("open \(a[1]) with arguments") { done in
            NSWorkspace.shared.openApplication(at: URL(fileURLWithPath: a[1]),
                                               configuration: config) { _, e in done(e) }
        }
    case "command-file" where a.count == 3:
        // Writes a .command file in the sandbox and opens it with the given app.
        let file = URL(fileURLWithPath: NSTemporaryDirectory() + "pilotlight-test.command")
        do {
            try "#!/bin/sh\n\(a[2])\n".write(to: file, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
        } catch {
            return report("write the .command file", false, error.localizedDescription)
        }
        let quarantined = getxattr(file.path, "com.apple.quarantine", nil, 0, 0, 0) >= 0
        report("write the .command file", true, "\(file.path), quarantined: \(quarantined)")
        waitFor("open it with \(a[1])") { done in
            NSWorkspace.shared.open([file], withApplicationAt: URL(fileURLWithPath: a[1]),
                                    configuration: NSWorkspace.OpenConfiguration()) { _, e in done(e) }
        }
    case "url" where a.count == 2:
        guard let url = URL(string: a[1]) else { return report("open the link", false, "not a URL") }
        waitFor("open \(url.scheme ?? "") link") { done in
            NSWorkspace.shared.open(url, configuration: NSWorkspace.OpenConfiguration()) { _, e in done(e) }
        }
    default:
        report("launch", false, "unknown step: see launch.sh")
    }
}

/// NSWorkspace answers on another queue. Whether the app then did the right thing, the user sees.
func waitFor(_ name: String, _ start: (@escaping (Error?) -> Void) -> Void) {
    let finished = DispatchSemaphore(value: 0)
    var failure: Error?
    start { e in
        failure = e
        finished.signal()
    }
    if finished.wait(timeout: .now() + 15) == .timedOut {
        return report(name, false, "no answer in 15 s")
    }
    report(name, failure == nil, failure.map { "\($0)" } ?? "macOS accepted it: now look at the screen")
}
