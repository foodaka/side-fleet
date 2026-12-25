import Observation
import SidefleetKit
import UIKit

/// This phone's address for Apple's push service, given to the control plane when it can use it.
@MainActor
@Observable
final class PushRegistration {
    static let shared = PushRegistration()

    /// The control plane has this phone and pushes to it.
    /// Remembered, so a launch in the background knows before it has asked again.
    private(set) var active = UserDefaults.standard.bool(forKey: PushRegistration.activeKey) {
        didSet { UserDefaults.standard.set(active, forKey: Self.activeKey) }
    }
    private static let activeKey = "sidefleet_push_active"
    @ObservationIgnored private var token: String?

    /// Ask iOS for the address. A build without the push entitlement gets none, and the app falls back
    /// to looking for itself.
    func register() { UIApplication.shared.registerForRemoteNotifications() }

    func registerIfAllowed() async {
        if await Notifier.shared.status() == .authorized { register() }
    }

    func received(_ data: Data) {
        token = data.map { String(format: "%02x", $0) }.joined()
        Task { await send() }
    }

    /// Give it to the control plane you're signed in to.
    func send() async {
        guard let token, let stores = AppSession.shared.stores, !stores.isDemo, !stores.fleet.needsSignIn else { return }
        guard stores.prefs.notifications else { return await forget(api: stores.api) }
        do {
            try await stores.api.registerPhone(token: token, app: Bundle.main.bundleIdentifier ?? "", sandbox: Self.sandbox)
            active = true
        } catch APIError.transport {
            // No signal now says nothing about what it knows.
        } catch {
            active = false
        }
    }

    func forget(api: API) async {
        active = false
        // Even if the control plane can't be told, Apple stops delivering here. The next sign-in asks again.
        UIApplication.shared.unregisterForRemoteNotifications()
        if let token { try? await api.forgetPhone(token: token) }
        token = nil
    }

    /// Debug builds get their addresses from Apple's sandbox.
    private static var sandbox: Bool {
        #if DEBUG
        true
        #else
        false
        #endif
    }
}
