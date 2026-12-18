import SwiftUI

@main
struct PilotlightApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate
    @State private var model = AppModel()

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

        Settings {
            SettingsView().environment(model)
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool { false }
}
