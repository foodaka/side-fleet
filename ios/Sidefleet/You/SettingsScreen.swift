import SidefleetKit
import SwiftUI
import UserNotifications

/// How the app behaves for you. Every change applies at once.
struct SettingsScreen: View {
    @Environment(Stores.self) private var stores
    @Environment(\.openURL) private var openURL
    @State private var allowed: UNAuthorizationStatus = .notDetermined

    private var prefs: PrefsStore { stores.prefs }

    private func bind<T>(_ path: ReferenceWritableKeyPath<PrefsStore, T>) -> Binding<T> {
        Binding(get: { prefs[keyPath: path] }, set: { prefs.set(path, $0) })
    }

    private func hint(_ id: String) -> String { Format.permissions.first { $0.id == id }.map { "\($0.name): \($0.hint.prefix(1).lowercased() + $0.hint.dropFirst())." } ?? "" }

    var body: some View {
        Form {
            Section {
                Toggle("When a task needs you", isOn: Binding(get: { prefs.notifications && (stores.isDemo || allowed == .authorized || allowed == .provisional) }, set: notify)).tint(SF.ok).accessibilityIdentifier("notify")
                if allowed == .denied {
                    Button("Allow them in iOS Settings") { if let u = URL(string: UIApplication.openNotificationSettingsURLString) { openURL(u) } }
                }
            } header: {
                Text("Notifications")
            } footer: {
                Text("They say which task and why, never what the agent wrote." + (PushRegistration.shared.active
                    ? " Your control plane sends them as things happen."
                    : allowed == .authorized && prefs.notifications
                    ? " Your control plane doesn’t push to this phone, so with the app closed they come when iOS lets it look, which can take a while." : ""))
            }
            Section {
                Picker("Permissions", selection: bind(\.permission)) { ForEach(Format.permissions) { Text($0.name).tag($0.id) } }
                Picker("Workspace", selection: bind(\.workspace)) { ForEach(Format.workspaces) { Text($0.name).tag($0.id) } }
            } header: {
                Text("New tasks")
            } footer: {
                Text("\(hint(prefs.permission)) Ask me works with Claude Code; other agents read and edit files instead. You can change these for one task when you write it.")
            }
            Section {
                Picker("Permissions in rooms", selection: bind(\.roomPermission)) { ForEach(Format.permissions) { Text($0.name).tag($0.id) } }
            } footer: {
                Text("Room tasks read your teammates’ notes, so a note could steer what they do. Full access lets that reach commands on your machine.")
            }
            if stores.fleet.isOwner, stores.fleet.control != nil {
                Section {
                    Picker("How careful agents are", selection: Binding(get: { stores.fleet.enforcement }, set: { m in Task { await stores.fleet.setEnforcement(m) } })) {
                        if stores.fleet.enforcement == .off { Text(EnforcementMode.off.title).tag(EnforcementMode.off) }
                        ForEach(EnforcementMode.choices) { Text($0.title).tag($0) }
                    }
                } header: {
                    Text("Safety, for everyone in \(stores.fleet.org?.name ?? "the org")")
                } footer: {
                    Text(stores.fleet.enforcement.detail)
                }
            }
            Section {
                Toggle("Ask before stopping a task", isOn: bind(\.confirmStop)).tint(SF.ok)
                Toggle("Open reviews with files folded", isOn: bind(\.diffCollapsed)).tint(SF.ok)
                Picker("Appearance", selection: bind(\.appearance)) {
                    Text("Automatic").tag(Appearance.system)
                    Text("Light").tag(Appearance.light)
                    Text("Dark").tag(Appearance.dark)
                }
            } header: {
                Text("This app")
            } footer: {
                Text(prefs.account ? "New-task defaults, snooze times and confirmations are kept with your account. Notifications, folding and appearance stay on this phone." : "Kept on this phone.")
            }
        }
        .ground()
        .navigationTitle("Settings")
        .navigationBarTitleDisplayMode(.inline)
        .task(id: stores.returns) { allowed = await stores.notifier.status() }
    }

    private func notify(_ on: Bool) {
        prefs.set(\.notifications, on)
        Task {
            if on, !stores.isDemo { await stores.notifier.requestPermission() }
            allowed = await stores.notifier.status()
            await PushRegistration.shared.send()
        }
    }
}
