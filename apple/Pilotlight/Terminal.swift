import AppKit

/// Opens a terminal app with a command. A sandboxed app cannot do that itself: its files are
/// quarantined, and it may not send Apple events. So the user saves `terminalScript()` once in the app's
/// Application Scripts folder, and the app runs it, outside the sandbox. Which terminal apps it knows,
/// and how each is asked, is in the Rust core.
@MainActor
enum Terminal {
    /// The app that macOS opens `ssh://` links with.
    static var systemDefault: URL? {
        NSWorkspace.shared.urlForApplication(toOpen: URL(string: "ssh://localhost")!)
    }

    static var scriptsFolder: URL? {
        try? FileManager.default.url(
            for: .applicationScriptsDirectory, in: .userDomainMask, appropriateFor: nil, create: false)
    }

    /// Nil = it opened, or the user cancelled. Otherwise the reason, for the user. `choice` from Settings.
    static func open(_ command: String, in choice: AppChoice?) async -> String? {
        let known = terminalApps()
        let app: URL
        let bundleId: String
        switch choice {
        case .off:
            return nil
        case .app(let id):
            let name = known.first { $0.bundleId == id }?.name ?? id
            guard let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: id) else {
                return "\(name) is not installed. Choose another terminal app in Settings > General."
            }
            app = url
            bundleId = id
        case nil:
            guard let url = systemDefault, let id = Bundle(url: url)?.bundleIdentifier else {
                return "No app on this Mac opens ssh:// links. Choose a terminal app in Settings > General."
            }
            guard known.contains(where: { $0.bundleId == id }) else {
                let name = FileManager.default.displayName(atPath: url.path)
                return "Your default terminal app, \(name), is not supported yet. Choose another in Settings > General."
            }
            app = url
            bundleId = id
        }
        guard let folder = scriptsFolder else {
            return "This Mac has no Application Scripts folder for Pilotlight."
        }
        let script = folder.appending(path: terminalScriptName())
        if (try? String(contentsOf: script, encoding: .utf8)) != terminalScript() {
            switch save(in: folder) {
            case .saved: break
            case .cancelled: return nil
            case .failed(let why): return why
            }
        }
        let errors = Pipe()
        do {
            let task = try NSUserUnixTask(url: script)
            task.standardError = errors.fileHandleForWriting
            try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, any Error>) in
                task.execute(withArguments: [bundleId, app.path, command]) { error in
                    if let error { done.resume(throwing: error) } else { done.resume() }
                }
            }
            try? errors.fileHandleForWriting.close()
            return nil
        } catch {
            try? errors.fileHandleForWriting.close()
            let said = String(decoding: errors.fileHandleForReading.availableData, as: UTF8.self)
                .trimmingCharacters(in: .whitespacesAndNewlines)
            return said.isEmpty ? "The terminal script did not run: \(error.localizedDescription)" : said
        }
    }

    private enum Saved {
        case saved, cancelled
        case failed(String)
    }

    /// Only the user can put a script there. The panel opens in the right folder, with the right name.
    private static func save(in folder: URL) -> Saved {
        NSApp.activate(ignoringOtherApps: true)
        let panel = NSSavePanel()
        panel.directoryURL = folder
        panel.nameFieldStringValue = terminalScriptName()
        panel.canCreateDirectories = false
        panel.title = "Allow Pilotlight to Open a Terminal"
        panel.message = """
            Pilotlight needs this small script to open a terminal. It asks your terminal app to run \
            one command in a new window, and does nothing else. Save it here, in this folder, with this name.
            """
        panel.prompt = "Save Script"
        guard panel.runModal() == .OK, let url = panel.url else { return .cancelled }
        let expected = folder.appending(path: terminalScriptName()).standardizedFileURL
        guard url.standardizedFileURL == expected else {
            return .failed("The script must be saved in the folder that the panel opened, as \(terminalScriptName()).")
        }
        do {
            try terminalScript().write(to: url, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
            return .saved
        } catch {
            return .failed("The script could not be saved: \(error.localizedDescription)")
        }
    }
}
