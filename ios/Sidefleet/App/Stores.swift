import Observation
import SidefleetKit
import SwiftUI

enum AppTab: String, Hashable, CaseIterable { case tasks, pulls, machines, you }

/// A screen pushed onto a tab.
enum Dest: Hashable {
    case thread(String)
    case archived
    case rooms
    case room(String)
    case usage
    case team
    case settings
}

/// Everything for one signed-in control plane, and where the app is in it.
@MainActor
@Observable
final class Stores {
    let api: API
    let toasts = ToastCenter()
    let fleet: FleetStore
    let inbox: InboxStore
    let held: HeldStore
    let prefs: PrefsStore
    let seen: SeenStore
    let dismissedPRs: DismissedPRStore
    let pullRequests: PullRequestsStore
    let usage: UsageStore
    let rooms: RoomsStore
    let team: TeamStore
    /// The new-task box keeps what you've typed while you look at something else.
    let newTask: NewTaskModel
    @ObservationIgnored let drafts: DraftStore
    @ObservationIgnored let notifier = Notifier.shared
    let controlURL: URL?
    let isDemo: Bool
    @ObservationIgnored let snapshot: SnapshotBackend?
    /// Signing out ends the session this belongs to, so the session does it.
    @ObservationIgnored var onSignOut: (@MainActor () -> Void)?

    // MARK: Where you are

    var tab: AppTab = .tasks { didSet { moved() } }
    var tasksPath: [Dest] = [] { didSet { moved() } }
    var pullsPath: [Dest] = [] { didSet { moved() } }
    var machinesPath: [Dest] = [] { didSet { moved() } }
    var youPath: [Dest] = [] { didSet { moved() } }
    /// The new-task sheet is up.
    var composing = false { didSet { if !composing { moved() } } }
    /// A machine's signed-out agent being signed in (its sheet is up).
    var signInTarget: SignInTarget?
    /// An invite being looked at (its sheet is up).
    var joining: JoinCode?
    /// The app is in front, so what's on screen counts as seen.
    private(set) var appActive = true
    /// Bumps each time the app comes back to the front, for open threads to catch up.
    private(set) var returns = 0

    @ObservationIgnored private var planner = NotificationPlanner()
    @ObservationIgnored private var inboxConnected = false
    @ObservationIgnored private var prefsConnected = false
    @ObservationIgnored private var pushConnected = false
    @ObservationIgnored private var awaySince: Date?
    @ObservationIgnored private var polling = true
    @ObservationIgnored let defaults: UserDefaults
    /// Threads with a screen, by id, for a reply that comes back from a notification.
    @ObservationIgnored let openThreads = NSMapTable<NSString, ThreadController>.strongToWeakObjects()

    init(backend: Backend, controlURL: URL?, isDemo: Bool = false, defaults: UserDefaults = .standard) {
        self.defaults = defaults
        api = API(backend: backend)
        snapshot = backend as? SnapshotBackend
        fleet = FleetStore(api: api, toasts: toasts, defaults: defaults)
        inbox = InboxStore(api: api)
        held = HeldStore(fleet: fleet)
        prefs = PrefsStore(defaults: defaults)
        seen = SeenStore(defaults: defaults)
        dismissedPRs = DismissedPRStore(defaults: defaults)
        drafts = DraftStore(defaults: defaults)
        newTask = NewTaskModel(fleet: fleet, prefs: prefs, defaults: defaults)
        pullRequests = PullRequestsStore(api: api)
        usage = UsageStore(api: api)
        rooms = RoomsStore(fleet: fleet)
        team = TeamStore(fleet: fleet)
        self.controlURL = controlURL
        self.isDemo = isDemo
        newTask.task = drafts[DraftStore.newTask]
    }

    var path: [Dest] {
        switch tab {
        case .tasks: tasksPath
        case .pulls: pullsPath
        case .machines: machinesPath
        case .you: youPath
        }
    }

    var openThreadID: String? {
        if case .thread(let id)? = path.last { return id }
        return nil
    }

    /// Push a thread onto the tab you're on.
    func open(_ thread: String) { push(.thread(thread)) }

    func push(_ dest: Dest) {
        guard path.last != dest else { return }
        switch tab {
        case .tasks: tasksPath.append(dest)
        case .pulls: pullsPath.append(dest)
        case .machines: machinesPath.append(dest)
        case .you: youPath.append(dest)
        }
    }

    /// Go straight to a thread from outside: a notification, a link, a task just started.
    /// `org` when it may be in another of yours.
    func jump(to thread: String, org: String? = nil) {
        composing = false
        signInTarget = nil
        if let org, org != fleet.org?.id, fleet.me?.orgs.contains(where: { $0.id == org }) == true { switchOrg(org) }
        guard openThreadID != thread else { return }
        tab = .tasks
        tasksPath = [.thread(thread)]
    }

    /// `sidefleet://runs/<id>`, `sidefleet://new`, `sidefleet://join/<code>`.
    func open(url: URL) {
        guard url.scheme == "sidefleet" else { return }
        let rest = url.pathComponents.filter { $0 != "/" }
        switch url.host {
        case "runs": if let id = rest.first { jump(to: id) }
        case "new": composing = true
        case "machines": tab = .machines
        case "join": if let code = rest.first { joining = JoinCode(code: code) }
        default: break
        }
    }

    // MARK: Life

    func start() {
        fleet.onRefreshed = { [weak self] in self?.fleetRefreshed() }
        inbox.onChange = { [weak self] items in self?.inboxChanged(items) }
        if let snapshot { fleet.prime(from: snapshot) }
        fleet.start()
    }

    func stop() {
        fleet.stop()
        inbox.disconnect()
        fleet.onRefreshed = nil
        inbox.onChange = nil
        notifier.setBadge(0)
    }

    private func fleetRefreshed() {
        seen.start(fleet.runs)
        if !inboxConnected {
            inboxConnected = true
            inbox.connect()
        }
        // Signed in with GitHub: your settings follow you everywhere.
        if fleet.me?.user != nil, !prefsConnected {
            prefsConnected = true
            Task { await prefs.connect(api: api) }
        }
        if !pushConnected {
            pushConnected = true
            Task { await PushRegistration.shared.send() }
        }
        lookedAtThread()
        Task { await held.refresh() }
    }

    private func inboxChanged(_ items: [InboxItem]) {
        lookedAtThread()
        if !isDemo { notifier.setBadge(items.count) }
        // Something started or stopped waiting: the list follows now, not on the next poll.
        Task { await fleet.refresh() }
        let posts = planner.inboxChanged(items, visible: visibleThreadID)
        remember()
        if prefs.notifications, !isDemo { notifier.post(posts, items: items, org: fleet.org?.id) }
    }

    /// The background refresh's look at the inbox: compared with what was known when the app was last open.
    func inboxInBackground(_ items: [InboxItem]) {
        if let data = defaults.data(forKey: BackgroundRefresh.knownKey), let known = try? JSONDecoder().decode(NotificationPlanner.self, from: data) { planner = known }
        let posts = planner.inboxChanged(items, visible: nil)
        remember()
        notifier.setBadge(items.count)
        notifier.post(posts, items: items, org: fleet.org?.id)
    }

    /// A reply from a notification that didn't go: into the box, under whatever is there.
    func keepUnsent(_ text: String, thread id: String) {
        if let open = openThreads.object(forKey: id as NSString) { return open.add(text) }
        drafts[id] = [drafts[id], text].filter { !$0.isEmpty }.joined(separator: "\n\n")
    }

    /// Now that you've done something here, telling you about the next is worth asking for. iOS asks once.
    func offerNotifications() {
        guard !isDemo, prefs.notifications else { return }
        Task { await notifier.requestPermission() }
    }

    /// What's known now, for the background refresh to compare with.
    private func remember() {
        if let data = try? JSONEncoder().encode(planner) { defaults.set(data, forKey: BackgroundRefresh.knownKey) }
    }

    /// A task counts as seen only while you can see it.
    var visibleThreadID: String? { appActive && !composing ? openThreadID : nil }

    private func moved() {
        inbox.leave(openThreadID)
        lookedAtThread()
    }

    private func lookedAtThread() {
        guard let id = visibleThreadID else { return }
        if let r = fleet.runs.first(where: { $0.id == id }) { seen.mark(r) }
        inbox.open(id)
        notifier.clear(thread: id)
    }

    func setAppActive(_ active: Bool) {
        guard active != appActive else { return }
        appActive = active
        if active {
            let away = awaySince.map { Date().timeIntervalSince($0) } ?? 0
            awaySince = nil
            // Polling again asks at once; if it never stopped, ask now rather than at the next turn.
            if polling { fleet.setActive(true) } else { fleet.start() }
            polling = true
            // A glance at Control Center cuts nothing; a real absence does, without telling the streams.
            if away > 3 {
                // The list says what happened meanwhile; a banner for each on top of it would be noise.
                planner = NotificationPlanner()
                if inboxConnected { inbox.reconnect() }
                returns += 1
            }
            lookedAtThread()
            Task { await prefs.pull() }
        } else {
            awaySince = Date()
        }
    }

    /// Out of sight: iOS will suspend the app, so stop asking and leave the rest to notifications.
    func enteredBackground() {
        fleet.stop()
        polling = false
        if !isDemo, prefs.notifications { BackgroundRefresh.schedule() }
    }

    func switchOrg(_ id: String) {
        guard id != fleet.org?.id else { return }
        tasksPath = []
        pullsPath = []
        machinesPath = []
        rooms.reset()
        pullRequests.reset()
        team.reset()
        held.reset()
        usage.reset()
        // The new org's inbox isn't news: the first look only remembers.
        planner = NotificationPlanner()
        fleet.switchOrg(id)
        inbox.connect()
    }

    /// How many things wait on you, for the tab's badge.
    var needsCount: Int {
        let ids = Set(inbox.items.map(\.id)).union(held.items.map { $0.taskID ?? $0.id })
        return ids.count
    }

    /// Machines that want something from you: asking to join, or with an agent signed out.
    var machinesCount: Int { fleet.pending.count + SignInRules.targets(in: fleet.mine).count }
}

struct JoinCode: Identifiable {
    var code: String
    var id: String { code }
}

/// Signed in or out, and to where.
@MainActor
@Observable
final class AppSession {
    static let shared = AppSession()

    private(set) var stores: Stores?
    /// Opened while signed out, for after.
    @ObservationIgnored private var pendingURL: URL?
    private static let urlKey = "sidefleet_control_url"
    private static let whoKey = "sidefleet_signed_in_as"
    private static let demoSuite = "xyz.sidefleet.ios.demo"

    var savedURL: String { UserDefaults.standard.string(forKey: Self.urlKey) ?? "" }

    private init() {
        if LaunchOptions.demo {
            startDemo()
            LaunchOptions.apply(to: stores)
            return
        }
        if LaunchOptions.signedOut { return }
        if let url = URL(string: savedURL), url.scheme != nil, let credential = Keychain.load() {
            activate(real(url, credential), url: url)
        }
    }

    private static var snapshotFolder: URL {
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("first-screen", isDirectory: true)
    }

    private func real(_ url: URL, _ credential: Credential) -> SnapshotBackend {
        SnapshotBackend(HTTPBackend(baseURL: url, credential: credential), folder: Self.snapshotFolder)
    }

    private func activate(_ backend: Backend, url: URL?, isDemo: Bool = false, defaults: UserDefaults = .standard) {
        let s = Stores(backend: backend, controlURL: url, isDemo: isDemo, defaults: defaults)
        stores = s
        s.onSignOut = { [weak self] in Task { await self?.signOut() } }
        s.start()
        if let url = pendingURL {
            pendingURL = nil
            s.open(url: url)
        }
    }

    /// Made-up machines and tasks, with settings of their own so looking around changes nothing.
    func startDemo() {
        let defaults = UserDefaults(suiteName: Self.demoSuite) ?? .standard
        defaults.removePersistentDomain(forName: Self.demoSuite)
        activate(DemoBackend(), url: URL(string: "https://sidefleet.example.com"), isDemo: true, defaults: defaults)
    }

    func open(url: URL) {
        // Behind the sign-in screen the old stores are still there, and about to be replaced.
        if let stores, !needsSignIn { stores.open(url: url) } else { pendingURL = url }
    }

    /// Signed out because the control plane said so (a revoked key, an ended session).
    var needsSignIn: Bool { stores?.fleet.needsSignIn ?? true }

    /// The saved credential the control plane just turned away, so the sign-in screen can say why it's showing.
    var rejectedCredential: Credential? { stores?.fleet.needsSignIn == true ? Keychain.load() : nil }

    /// Checks the credential before keeping it. Throws what the control plane said.
    func signIn(url: URL, credential: Credential) async throws {
        let me = try await API(backend: HTTPBackend(baseURL: url, credential: credential)).me()
        // Someone else, or another server: nothing of the last sign-in shows, not even for a moment.
        let who = "\(url.absoluteString) \(me.user?.id ?? "key")"
        if UserDefaults.standard.string(forKey: Self.whoKey) != who { Self.wipe() }
        UserDefaults.standard.set(who, forKey: Self.whoKey)
        UserDefaults.standard.set(url.absoluteString, forKey: Self.urlKey)
        Keychain.save(credential)
        stores?.stop()
        activate(real(url, credential), url: url)
        await PushRegistration.shared.registerIfAllowed()
    }

    /// What an account leaves on the phone: its list, its drafts, its org and what it was told about.
    private static func wipe() {
        let d = UserDefaults.standard
        DraftStore(defaults: d).clear()
        FleetStore.forgetOrg(in: d)
        d.removeObject(forKey: BackgroundRefresh.knownKey)
        d.removeObject(forKey: whoKey)
        try? FileManager.default.removeItem(at: snapshotFolder)
    }

    func signOut() async {
        guard let s = stores else { return }
        s.stop()
        if s.isDemo {
            stores = nil
            return
        }
        await PushRegistration.shared.forget(api: s.api)
        if s.fleet.me?.user != nil { try? await s.api.signOut() }
        // Whoever signs in next starts in their own first org, with nothing of yours on the phone.
        s.snapshot?.clear()
        Self.wipe()
        stores = nil
        Keychain.clear()
    }
}

/// What the app was started with: the demo and where to open it, for tests, screenshots and Xcode.
///   --demo                      made-up data, no network
///   --signed-out                the sign-in screen, whatever is saved
///   --appearance light|dark
///   --open sidefleet://runs/demo-rate
///   --tab machines
enum LaunchOptions {
    private static var args: [String] { ProcessInfo.processInfo.arguments }
    static var demo: Bool { args.contains("--demo") }
    static var signedOut: Bool { args.contains("--signed-out") }

    private static func value(_ name: String) -> String? {
        guard let i = args.firstIndex(of: name), i + 1 < args.count else { return nil }
        return args[i + 1]
    }

    @MainActor
    static func apply(to stores: Stores?) {
        guard let stores else { return }
        if let a = value("--appearance").flatMap(Appearance.init(rawValue:)) { stores.prefs.appearance = a }
        if let t = value("--tab").flatMap(AppTab.init(rawValue:)) { stores.tab = t }
        if let url = value("--open").flatMap(URL.init(string:)) { stores.open(url: url) }
    }
}
