import SidefleetKit
import SwiftUI

@main
struct SidefleetApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var session = AppSession.shared
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            RootView(session: session)
                .onOpenURL { session.open(url: $0) }
        }
        .onChange(of: phase) { _, phase in
            switch phase {
            case .active: session.stores?.setAppActive(true)
            case .inactive: session.stores?.setAppActive(false)
            case .background:
                session.stores?.setAppActive(false)
                session.stores?.enteredBackground()
            @unknown default: break
            }
        }
        .backgroundTask(.appRefresh(BackgroundRefresh.id)) { await BackgroundRefresh.run() }
    }
}

final class AppDelegate: NSObject, UIApplicationDelegate {
    func application(_ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        Notifier.shared.setUp()
        Task { await PushRegistration.shared.registerIfAllowed() }
        return true
    }

    func application(_ application: UIApplication, configurationForConnecting session: UISceneSession, options: UIScene.ConnectionOptions) -> UISceneConfiguration {
        // Started from the Home Screen's New Task.
        if let item = options.shortcutItem { SceneDelegate.run(item) }
        let config = UISceneConfiguration(name: nil, sessionRole: session.role)
        config.delegateClass = SceneDelegate.self
        return config
    }

    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken token: Data) {
        PushRegistration.shared.received(token)
    }
}

final class SceneDelegate: NSObject, UIWindowSceneDelegate {
    func windowScene(_ scene: UIWindowScene, performActionFor item: UIApplicationShortcutItem) async -> Bool {
        Self.run(item)
        return true
    }

    @MainActor
    static func run(_ item: UIApplicationShortcutItem) {
        if item.type == "new-task", let url = URL(string: "sidefleet://new") { AppSession.shared.open(url: url) }
    }
}
