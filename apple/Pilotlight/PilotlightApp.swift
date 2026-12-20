import SwiftUI
import UserNotifications

@main
struct PilotlightApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate
    @State private var model = AppModel()
    @Environment(\.openWindow) private var openWindow

    var body: some Scene {
        // First, because an app whose first scene is a Window quits when that window closes.
        MenuBarExtra {
            PanelView().environment(model)
        } label: {
            MenuBarIcon(host: model.primaryHost, status: model.primaryStatus)
        }
        .menuBarExtraStyle(.window)

        Window("Pilotlight", id: MainView.windowID) {
            MainView().environment(model)
        }
        .defaultSize(width: 1000, height: 760)

        // Not a `Settings` scene: the menu-bar panel cannot open that while the main window is closed.
        Window("Pilotlight Settings", id: SettingsView.windowID) {
            SettingsView().environment(model)
        }
        .windowResizability(.contentSize)
        .commandsReplaced {
            CommandGroup(replacing: .appSettings) {
                Button("Settings…") { openWindow(id: SettingsView.windowID) }
                    .keyboardShortcut(",")
            }
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    func applicationDidFinishLaunching(_: Notification) {
        UNUserNotificationCenter.current().delegate = self
    }

    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool { false }

    /// Without this, macOS hides notifications while the app is active, for example in Settings.
    nonisolated func userNotificationCenter(
        _: UNUserNotificationCenter, willPresent _: UNNotification
    ) async -> UNNotificationPresentationOptions { [.banner, .sound] }
}
