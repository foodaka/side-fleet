import BackgroundTasks
import SidefleetKit
import SwiftUI
import UserNotifications

/// Notifications for tasks that start waiting on you. They carry the task's title and the reason, never
/// agent output. A held command says so and opens the task: approving something you can't read from the
/// lock screen isn't offered.
@MainActor
final class Notifier: NSObject {
    static let shared = Notifier()

    private static let finished = "finished", held = "held", other = "task"
    private static let replyAction = "reply"
    private let center = UNUserNotificationCenter.current()

    /// Before the app finishes launching, so a tap that started it is heard.
    func setUp() {
        center.delegate = self
        let reply = UNTextInputNotificationAction(
            identifier: Self.replyAction, title: "Reply", options: [.authenticationRequired], icon: UNNotificationActionIcon(systemImageName: "arrowshape.turn.up.left"),
            textInputButtonTitle: "Send", textInputPlaceholder: "What next?")
        let review = UNNotificationAction(identifier: "review", title: "Review the command", options: [.foreground], icon: UNNotificationActionIcon(systemImageName: "hand.raised"))
        center.setNotificationCategories([
            UNNotificationCategory(identifier: Self.finished, actions: [reply], intentIdentifiers: []),
            UNNotificationCategory(identifier: Self.held, actions: [review], intentIdentifiers: []),
            UNNotificationCategory(identifier: Self.other, actions: [], intentIdentifiers: []),
        ])
    }

    /// Asks once; iOS remembers the answer. Returns whether they may show.
    @discardableResult
    func requestPermission() async -> Bool {
        let ok = (try? await center.requestAuthorization(options: [.alert, .sound, .badge])) ?? false
        if ok { PushRegistration.shared.register() }
        return ok
    }

    func status() async -> UNAuthorizationStatus { await center.notificationSettings().authorizationStatus }

    func post(_ posts: [NotificationPlanner.Post], items: [InboxItem]) {
        // The control plane pushes these itself: one notification each, not two.
        guard !PushRegistration.shared.active else { return }
        for p in posts {
            let item = items.first { $0.id == p.threadID }
            let content = UNMutableNotificationContent()
            content.title = p.title
            content.body = p.body
            content.sound = .default
            content.threadIdentifier = p.threadID
            content.categoryIdentifier = item?.reason == "finished" ? Self.finished : item?.isHeld == true ? Self.held : Self.other
            // An agent stands still until you answer.
            content.interruptionLevel = item?.isHeld == true ? .timeSensitive : .active
            content.userInfo = ["id": p.threadID, "kind": item?.isMachine == true ? "machine" : "task"]
            // One per task: a newer reason takes the older one's place.
            center.add(UNNotificationRequest(identifier: p.threadID, content: content, trigger: nil))
        }
    }

    /// You're looking at it: nothing left to tell.
    func clear(thread: String) {
        center.removeDeliveredNotifications(withIdentifiers: [thread])
        Task {
            let ids = await center.deliveredNotifications().filter { $0.request.content.threadIdentifier == thread }.map(\.request.identifier)
            if !ids.isEmpty { center.removeDeliveredNotifications(withIdentifiers: ids) }
        }
    }

    func setBadge(_ n: Int) { center.setBadgeCount(n) }
}

extension Notifier: UNUserNotificationCenterDelegate {
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions {
        let id = notification.request.content.userInfo["id"] as? String
        // Not about the task you're reading.
        return await MainActor.run { AppSession.shared.stores?.visibleThreadID == id ? [] : [.banner, .sound, .list] }
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let info = response.notification.request.content.userInfo
        guard let id = info["id"] as? String else { return }
        let text = (response as? UNTextInputNotificationResponse)?.userText
        let machine = info["kind"] as? String == "machine"
        await Self.act(id: id, reply: text, machine: machine)
    }

    @MainActor
    private static func act(id: String, reply: String?, machine: Bool) async {
        guard let stores = AppSession.shared.stores else { return }
        if let reply = reply?.trimmingCharacters(in: .whitespacesAndNewlines), !reply.isEmpty {
            do {
                _ = try await stores.api.sendMessage(root: id, body: ["task": .string(reply)])
                await stores.inbox.dismiss(id)
            } catch {
                // Kept, so it's in the box when the task is opened.
                stores.drafts[id] = reply
                shared.failed(id: id, error: error)
            }
        } else if machine {
            stores.tab = .machines
            stores.machinesPath = []
        } else {
            stores.jump(to: id)
        }
    }

    private func failed(id: String, error: Error) {
        let content = UNMutableNotificationContent()
        content.title = "Your reply wasn’t sent"
        content.body = "\(error.localizedDescription) It’s saved in the task’s reply box."
        content.userInfo = ["id": id, "kind": "task"]
        content.threadIdentifier = id
        center.add(UNNotificationRequest(identifier: "\(id)-reply", content: content, trigger: nil))
    }
}

/// Looks for news while the app is closed, when iOS lets it: every quarter of an hour at the very best,
/// often much less. Push does it properly; this covers control planes that can't push.
enum BackgroundRefresh {
    static let id = "xyz.sidefleet.ios.refresh"
    static let knownKey = "sidefleet_notified"

    static func schedule() {
        let request = BGAppRefreshTaskRequest(identifier: id)
        request.earliestBeginDate = Date().addingTimeInterval(15 * 60)
        try? BGTaskScheduler.shared.submit(request)
    }

    @MainActor
    static func run() async {
        guard let stores = AppSession.shared.stores, !stores.isDemo, stores.prefs.notifications else { return }
        schedule()
        guard let items = try? await stores.api.inbox() else { return }
        var planner = stores.defaults.data(forKey: knownKey).flatMap { try? JSONDecoder().decode(NotificationPlanner.self, from: $0) } ?? NotificationPlanner()
        let posts = planner.inboxChanged(items, visible: nil)
        if let data = try? JSONEncoder().encode(planner) { stores.defaults.set(data, forKey: knownKey) }
        stores.notifier.setBadge(items.count)
        stores.notifier.post(posts, items: items)
    }
}
