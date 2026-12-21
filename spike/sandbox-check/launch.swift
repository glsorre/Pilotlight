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
        report("write the .command file", true, file.path)
        openFile(file, with: a[1])
    case "terminal-file" where a.count == 2:
        // Terminal's own settings file, a document: the window runs CommandString in the shell.
        let file = URL(fileURLWithPath: NSTemporaryDirectory() + "pilotlight-test.terminal")
        let settings: [String: Any] = [
            "type": "Window Settings", "name": "Pilotlight test", "ProfileCurrentVersion": 2.07,
            "CommandString": a[1], "RunCommandAsShell": false,
        ]
        do {
            let data = try PropertyListSerialization.data(fromPropertyList: settings, format: .xml, options: 0)
            try data.write(to: file)
        } catch {
            return report("write the .terminal file", false, error.localizedDescription)
        }
        report("write the .terminal file", true, file.path)
        openFile(file, with: "/System/Applications/Utilities/Terminal.app")
    case "user-script" where a.count >= 2:
        // A script the user put in the app's Application Scripts folder runs outside the sandbox.
        let folder = try? FileManager.default.url(for: .applicationScriptsDirectory, in: .userDomainMask,
                                                  appropriateFor: nil, create: false)
        guard let script = folder?.appending(path: a[1]) else {
            return report("find the Application Scripts folder", false, "none")
        }
        let task: NSUserUnixTask
        do { task = try NSUserUnixTask(url: script) } catch {
            return report("find \(script.path)", false, "\(error)")
        }
        waitFor("run \(a[1])") { done in task.execute(withArguments: Array(a.dropFirst(2))) { e in done(e) } }
    case "url" where a.count == 2:
        guard let url = URL(string: a[1]) else { return report("open the link", false, "not a URL") }
        waitFor("open \(url.scheme ?? "") link") { done in
            NSWorkspace.shared.open(url, configuration: NSWorkspace.OpenConfiguration()) { _, e in done(e) }
        }
    default:
        report("launch", false, "unknown step: see launch.sh")
    }
}

/// Also tries to clear the quarantine flag, which a sandboxed app is said not to be able to do.
func openFile(_ file: URL, with app: String) {
    let isQuarantined = { getxattr(file.path, "com.apple.quarantine", nil, 0, 0, 0) >= 0 }
    let before = isQuarantined()
    let cleared = removexattr(file.path, "com.apple.quarantine", 0) == 0
    report("quarantine", !isQuarantined(),
           "before: \(before), removexattr: \(cleared ? "ok" : errnoText()), after: \(isQuarantined())")
    waitFor("open \(file.lastPathComponent) with \(app)") { done in
        NSWorkspace.shared.open([file], withApplicationAt: URL(fileURLWithPath: app),
                                configuration: NSWorkspace.OpenConfiguration()) { _, e in done(e) }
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
