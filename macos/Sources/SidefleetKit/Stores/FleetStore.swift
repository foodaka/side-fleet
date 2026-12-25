import Foundation
import Observation

public enum Connection: Sendable, Hashable { case connecting, ok, unreachable, unauthorized }

/// A small message with an optional Undo. macOS has nothing native for this.
public struct Toast: Sendable, Identifiable {
    public let id = UUID()
    public var title: String
    public var detail: String?
    public var isError = false
    public var actionTitle: String?
    public var action: (@MainActor @Sendable () -> Void)?
}

@MainActor
@Observable
public final class ToastCenter {
    public private(set) var toasts: [Toast] = []

    public init() {}

    public func show(_ title: String, detail: String? = nil, isError: Bool = false, actionTitle: String? = nil, action: (@MainActor @Sendable () -> Void)? = nil) {
        let toast = Toast(title: title, detail: detail, isError: isError, actionTitle: actionTitle, action: action)
        toasts.append(toast)
        if toasts.count > 3 { toasts.removeFirst(toasts.count - 3) }
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(isError ? 7 : 5))
            self?.dismiss(toast.id)
        }
    }

    public func error(_ title: String, _ error: Error) {
        show(title, detail: error.localizedDescription, isError: true)
    }

    public func dismiss(_ id: UUID) { toasts.removeAll { $0.id == id } }
}

/// One machine's recent CPU, collected while the app runs, and what just happened on the fleet.
public enum FleetEvent: Sendable, Hashable {
    case beat(worker: String)
    case dispatch(worker: String)
    case done(worker: String)
}

/// Everything the screens share, refreshed from the control plane. A port of `Fleet` from
/// web/src/lib/sf/state.svelte.ts.
@MainActor
@Observable
public final class FleetStore {
    public private(set) var workers: [Worker] = []
    public private(set) var myMachines: [MyMachine] = []
    public private(set) var runs: [RunSummary] = []
    public private(set) var added: Set<String>?
    public private(set) var setup: Setup?
    public private(set) var conn: Connection = .connecting
    public private(set) var loaded = false
    public private(set) var archived: [RunSummary]?
    public private(set) var me: Me?
    public private(set) var pending: [Enrollment] = []
    public private(set) var members: [Member] = []
    public private(set) var orgID: String
    /// The time of the latest refresh: enough for lists. Live durations tick on their own.
    public private(set) var now = Date()
    /// Last 40 CPU readings per machine (about ten minutes at one reading per heartbeat).
    public private(set) var cpu: [String: [Double]] = [:]
    /// Bumps with each new fleet event, so the map can draw them.
    public private(set) var recentEvents: [FleetEvent] = []
    public private(set) var eventCounter = 0
    public private(set) var updatesCleared: String
    /// The org's enforcement mode, as the control plane last said; nil until it has (or when it's too old to say).
    public private(set) var control: ControlMode?
    /// Agents suspended on a machine: they take no new tasks there, whatever the mode.
    public private(set) var suspendedAgents: [ControlAgent] = []
    /// What the policies saw while only watching (watch mode only).
    public private(set) var insight: ControlInsight?
    /// Bumped when "Keep watching" hides the insight card, so views re-read it.
    public private(set) var insightTick = 0
    /// Titles given to threads since they were loaded, by thread id, so an open thread shows one at once.
    public private(set) var titles: [String: String] = [:]
    /// Threads whose agent is writing their title again.
    public private(set) var retitling: Set<String> = []
    /// How often a title being written again is checked on, and for how long.
    @ObservationIgnored public var titlePoll: Duration = .milliseconds(1500)
    @ObservationIgnored public var titleTimeout: TimeInterval = 4 * 60

    public let api: API
    public let toasts: ToastCenter
    /// Project icons and how the list groups by repo; the icons load with the fleet.
    public let projects: ProjectsStore
    /// After each refresh that worked: the app keeps its badge, read marks and notifications up to date from here.
    @ObservationIgnored public var onRefreshed: (@MainActor () -> Void)?
    @ObservationIgnored public let defaults: UserDefaults
    @ObservationIgnored private var pollTask: Task<Void, Never>?
    @ObservationIgnored private var active = true
    @ObservationIgnored private var membersFor = ""
    @ObservationIgnored private var membersAt = Date.distantPast
    @ObservationIgnored private var beats: [String: Date] = [:]
    @ObservationIgnored private var runStates: [String: RunStatus] = [:]
    @ObservationIgnored private var primed = false
    @ObservationIgnored private var migratedAdded = false

    private static let orgKey = "sidefleet_org"
    private static let clearedKey = "sf.updatesCleared"
    private static let insightKey = "sf.insightDismissed."

    public init(api: API, toasts: ToastCenter, defaults: UserDefaults = .standard) {
        self.api = api
        self.toasts = toasts
        self.defaults = defaults
        projects = ProjectsStore(api: api, toasts: toasts, defaults: defaults)
        orgID = defaults.string(forKey: Self.orgKey) ?? ""
        updatesCleared = defaults.string(forKey: Self.clearedKey) ?? ""
        api.backend.setOrg(orgID)
    }

    // MARK: Derived

    public var online: [Worker] { workers.filter(\.online) }
    /// Machines that run your tasks: each machine only runs its owner's.
    public var mine: [Worker] { workers.filter(\.mine) }
    public var myOnline: [Worker] { mine.filter(\.online) }
    /// The signed-in user's id; nil with the developer key.
    public var userID: String? { me?.user?.id }
    /// You haven't run a task here yet, whatever your teammates have.
    public var newHere: Bool { !runs.contains { !othersRun($0.run.createdBy) } }
    /// Several people share this org: show who started what.
    public var multi: Bool { members.count > 1 }
    public var needsSignIn: Bool { conn == .unauthorized }
    /// The org the app acts in.
    public var org: Org? { me?.orgs.first { $0.id == orgID } ?? me?.orgs.first }
    public var isOwner: Bool { org?.role == "owner" }

    /// The suspended agent of this kind on that machine, if any.
    public func suspendedAgent(on workerID: String?, kind: AgentID) -> ControlAgent? {
        guard let workerID else { return nil }
        return suspendedAgents.first { $0.workerID == workerID && $0.kind == kind.rawValue }
    }

    /// Reactivate a suspended agent from a task that waits for it (org owners only).
    public func reactivate(agentID: String, name: String) async {
        do {
            try await api.reactivateAgent(agentID)
            toasts.show("\(name) is active again")
            await refresh(retry: false)
        } catch {
            toasts.error("Could not reactivate", error)
        }
    }
    public var running: Int { runs.filter { $0.threadStatus == .running }.count }
    public var waitingApprovals: Int { runs.filter { $0.isLive }.reduce(0) { $0 + $1.pendingApprovals } }
    /// How hard the org's policies bite: off when the control plane doesn't say.
    public var enforcement: EnforcementMode { control?.mode ?? .off }
    /// "How careful should agents be?", once, before the first task.
    public var showsSafetyStep: Bool {
        Onboarding.showsSafetyStep(control: control, isOwner: isOwner, machineOnline: !myOnline.isEmpty, hasTasks: !runs.isEmpty)
    }
    /// Repos on your machines with a commit in the last 30 days, the most recent first.
    public var recentRepos: [String] { Onboarding.recentRepos(myOnline, now: now) }
    /// "What your policies saw" on Overview: watching, a command flagged (or a few checked), and not put away.
    public var showsInsight: Bool {
        guard insightWanted, let insight, insight.worthShowing else { return false }
        return true
    }
    /// Watching, with nothing to show yet: Overview says when the card will appear.
    public var insightPending: Bool {
        guard insightWanted, let insight else { return false }
        return !insight.worthShowing
    }
    private var insightWanted: Bool {
        _ = insightTick
        return enforcement == .watch && !defaults.bool(forKey: Self.insightKey + (org?.id ?? orgID))
    }

    /// A machine is updated by its owner; org owners only step in for one nobody owns.
    public func canUpdate(_ w: Worker) -> Bool { w.mine || (w.owner == nil && isOwner) }
    /// Its owner, or an org owner (to clean up after someone who left), may remove it.
    public func canRemove(_ w: Worker) -> Bool { w.mine || isOwner }

    /// Online machines on an older build that you may update and haven't asked to yet.
    public var updatable: [Worker] { workers.filter { $0.online && $0.outdated && !$0.updateRequested && canUpdate($0) } }
    public var updateNotice: Bool { !updatable.isEmpty && updatesCleared != (setup?.build ?? "") }

    /// The update notice's words.
    public var updateLabel: String { updatable.count == 1 ? "\(updatable[0].displayName) can update" : "\(updatable.count) machines can update" }

    /// A machine's name for people: its display name, else its id (gone, or not loaded yet).
    public func workerName(_ id: String?) -> String {
        guard let id else { return "" }
        return workers.first { $0.id == id }?.displayName ?? id
    }

    /// A user's login, if they are in this org.
    public func login(_ id: String?) -> String? { id.flatMap { id in members.first { $0.id == id }?.login } }

    /// Whether a thread (or message) was started by someone else; unknown authors count as yours.
    public func othersRun(_ createdBy: String?) -> Bool {
        guard let createdBy, let userID else { return false }
        return createdBy != userID
    }

    /// Every repo any machine reports, online machines first.
    public var allRepos: [String: [Worker]] {
        var out: [String: [Worker]] = [:]
        for w in workers.sorted(by: { $0.online && !$1.online }) {
            for r in w.capabilities.repos where !(out[r.key]?.contains(where: { $0.id == w.id }) ?? false) {
                out[r.key, default: []].append(w)
            }
        }
        return out
    }

    public var onlineRepos: Set<String> { Set(online.flatMap { $0.capabilities.repos.map(\.key) }) }

    /// Repos you started tasks in, newest first: the repo menu's Recent section.
    public var taskRepos: [String] {
        RepoSearch.recent(runs.filter { !othersRun($0.run.createdBy) && $0.run.kind == .agent }.map { (repo: $0.run.repo, at: $0.run.createdAt) }, limit: 10)
    }

    /// Every repo on your machines, online or not.
    public var myRepos: [String] { Array(Set(mine.flatMap { $0.capabilities.repos.map(\.key) })) }

    /// What the composer's repo menu offers: the chosen repos, or all of them when there are only a few.
    public var composerRepos: [String] {
        let picked: [String]
        if let added, !added.isEmpty {
            picked = Array(added)
        } else {
            picked = onlineRepos.count <= 8 ? Array(onlineRepos) : []
        }
        return picked.sorted()
    }

    public func cleared() {
        updatesCleared = setup?.build ?? ""
        defaults.set(updatesCleared, forKey: Self.clearedKey)
    }

    // MARK: Polling

    /// Every 5 seconds in front, every 30 behind: a laptop's battery matters, and the inbox stream carries what's urgent.
    public func start() {
        guard pollTask == nil else { return }
        pollTask = Task { [weak self] in
            while !Task.isCancelled {
                await self?.refresh()
                // Signed out: nothing more to learn until someone signs in, which starts afresh.
                if self?.conn == .unauthorized { break }
                let seconds = (self?.active ?? false) ? 5 : 30
                try? await Task.sleep(for: .seconds(seconds))
            }
        }
    }

    public func stop() {
        pollTask?.cancel()
        pollTask = nil
    }

    public func setActive(_ active: Bool) {
        self.active = active
        if active { Task { await refresh() } }
    }

    public func refresh(retry: Bool = true) async {
        do {
            async let me = api.me()
            async let workers = api.workers()
            async let runs = api.runs(limit: 100)
            // What isn't needed to run the app must not bring it down, on an older control plane especially.
            async let repos = try? api.addedRepos()
            async let pending = try? api.enrollments()
            async let machines = try? api.myMachines()
            let (m, w, r, added, enrollments, mine) = try await (me, workers, runs, repos, pending, machines)
            self.me = m
            self.workers = w
            self.runs = r
            self.pending = enrollments ?? []
            self.myMachines = mine ?? []
            if let added {
                self.added = Set(added)
                await migrateAdded(added, workers: w)
            }
            now = Date()
            ingest(w, r)
            if setup == nil { setup = try? await api.setup() }
            // An older control plane has no modes, which is the same as off.
            control = try? await api.controlMode()
            suspendedAgents = control == nil ? [] : ((try? await api.controlAgents()) ?? []).filter { $0.suspension != nil }
            insight = control?.mode == .watch ? try? await api.controlInsight() : nil
            await loadMembers()
            conn = .ok
            loaded = true
            onRefreshed?()
            // At most once a minute; an older control plane without icons keeps the defaults.
            await projects.load()
        } catch APIError.status(403, _) where !orgID.isEmpty && retry {
            // The remembered org is gone (left it, or another account): fall back to the first one.
            switchOrg("")
        } catch APIError.unauthorized {
            conn = .unauthorized
        } catch is CancellationError {
            return
        } catch {
            conn = .unreachable
        }
    }

    /// What an earlier launch saw, until the first refresh lands (`prime(from:)`).
    func show(me: Me, workers: [Worker], runs: [RunSummary], members: [Member]) {
        self.me = me
        self.workers = workers
        self.runs = runs
        self.members = members
        now = Date()
        loaded = true
    }

    private func loadMembers(force: Bool = false) async {
        guard me?.user != nil, let org else {
            members = []
            return
        }
        if !force, membersFor == org.id, Date().timeIntervalSince(membersAt) < 60 { return }
        membersFor = org.id
        membersAt = Date()
        if let list = try? await api.members(org: org.id) { members = list }
    }

    private func ingest(_ workers: [Worker], _ runs: [RunSummary]) {
        var events: [FleetEvent] = []
        for w in workers {
            let prev = beats[w.id]
            guard prev != w.lastHeartbeatAt else { continue }
            beats[w.id] = w.lastHeartbeatAt
            if let sys = w.capabilities.system { cpu[w.id] = Array(((cpu[w.id] ?? []) + [sys.cpuPercent]).suffix(40)) }
            if primed, prev != nil, w.online { events.append(.beat(worker: w.id)) }
        }
        for r in runs {
            let prev = runStates[r.id]
            runStates[r.id] = r.threadStatus
            guard primed, prev != r.threadStatus, let worker = r.run.workerID else { continue }
            if r.threadStatus == .running {
                events.append(.dispatch(worker: worker))
            } else if prev == .running {
                events.append(.done(worker: worker))
            }
        }
        primed = true
        recentEvents = events
        if !events.isEmpty { eventCounter += events.count }
    }

    // MARK: Control plane

    /// Org owners: pick how hard the policies bite. `quiet`: no toast (the safety step moves on by itself,
    /// and a first pick has no hand-edited policies to report).
    public func setEnforcement(_ mode: EnforcementMode, quiet: Bool = false) async {
        do {
            let answer = try await api.setControlMode(mode)
            control = answer
            insight = mode == .watch ? try? await api.controlInsight() : nil
            let kept = answer.skipped.map(\.name)
            if !quiet {
                toasts.show("Safety: \(mode.title)", detail: kept.isEmpty ? nil : "Left as you edited them: \(kept.joined(separator: ", "))")
            }
        } catch {
            toasts.error("Could not change the safety level", error)
        }
    }

    /// "Keep watching": put the insight card away for this org.
    public func dismissInsight() {
        defaults.set(true, forKey: Self.insightKey + (org?.id ?? orgID))
        insightTick += 1
    }

    // MARK: Lists

    public func loadArchived() async {
        do {
            archived = try await api.archivedRuns()
        } catch {
            toasts.error("Could not load archived tasks", error)
        }
    }

    /// Archive a thread (or bring it back), moving it between the lists at once; archiving offers an undo.
    public func setArchived(_ r: RunSummary, archived isArchived: Bool) async {
        let beforeRuns = runs, beforeArchived = archived
        var moved = r
        moved.run.archivedAt = isArchived ? Date() : nil
        func newest(_ list: [RunSummary]) -> [RunSummary] { list.sorted { $0.lastActivityAt > $1.lastActivityAt } }
        if isArchived {
            runs.removeAll { $0.id == r.id }
            if let list = archived { archived = newest([moved] + list) }
        } else {
            archived?.removeAll { $0.id == r.id }
            runs = newest([moved] + runs)
        }
        do {
            try await api.setArchived(run: r.id, archived: isArchived)
            if isArchived {
                toasts.show("Archived", detail: String(r.run.topic.prefix(80)), actionTitle: "Undo") { [weak self] in
                    Task { await self?.setArchived(moved, archived: false) }
                }
            }
        } catch {
            runs = beforeRuns
            archived = beforeArchived
            toasts.error(isArchived ? "Could not archive" : "Could not unarchive", error)
        }
        await refresh()
    }

    /// Pin a thread to the top of the list (or unpin it), at once.
    public func setPinned(_ r: RunSummary, pinned: Bool) async {
        let beforeRuns = runs, beforeArchived = archived
        let at: Date? = pinned ? (r.run.pinnedAt ?? Date()) : nil
        if let i = runs.firstIndex(where: { $0.id == r.id }) { runs[i].run.pinnedAt = at }
        if let i = archived?.firstIndex(where: { $0.id == r.id }) { archived?[i].run.pinnedAt = at }
        do {
            try await api.setPinned(run: r.id, pinned: pinned)
        } catch {
            runs = beforeRuns
            archived = beforeArchived
            toasts.error(pinned ? "Could not pin" : "Could not unpin", error)
        }
        await refresh()
    }

    /// Snooze a thread until a time (or wake it with nil), at once; snoozing offers an undo.
    public func setSnoozed(_ r: RunSummary, until: Date?) async {
        let before = runs
        if let i = runs.firstIndex(where: { $0.id == r.id }) { runs[i].run.snoozedUntil = until }
        do {
            try await api.snooze(run: r.id, until: until)
            if let until {
                toasts.show("Snoozed until \(Format.wakeLabel(until, now: Date()))", detail: String(r.run.topic.prefix(80)), actionTitle: "Undo") { [weak self] in
                    Task { await self?.setSnoozed(r, until: nil) }
                }
            }
        } catch {
            runs = before
            toasts.error(until != nil ? "Could not snooze" : "Could not unsnooze", error)
        }
        await refresh()
    }

    // MARK: Titles

    /// What a thread is called, with a title given here since it loaded.
    public func topic(_ root: Run) -> String { titles[root.id] ?? root.topic }

    /// Show `title` on the thread `id` everywhere.
    private func titled(_ id: String, _ title: String) {
        titles[id] = title
        if let i = runs.firstIndex(where: { $0.id == id }) { runs[i].run.title = title }
        if let i = archived?.firstIndex(where: { $0.id == id }) { archived?[i].run.title = title }
    }

    /// Rename a thread. Throws when the control plane refuses, for the sheet to say why.
    public func renameThread(_ id: String, title: String) async throws {
        guard let typed = ThreadTitle.typed(title) else {
            throw APIError.status(400, "a title is one line of 1 to \(ThreadTitle.maxChars) characters")
        }
        let root = try await api.renameThread(run: id, title: typed)
        titled(root.id, root.title ?? typed)
    }

    /// Have a thread's agent write its title again, on the thread's machine, and show it when it's done.
    public func regenerateTitle(_ id: String) async {
        guard !retitling.contains(id) else { return }
        retitling.insert(id)
        defer { retitling.remove(id) }
        do {
            var job = try await api.regenerateTitle(run: id)
            let until = Date().addingTimeInterval(titleTimeout)
            while !job.finished {
                guard Date() < until else { throw APIError.transport("The thread's machine didn't answer in time.") }
                try await Task.sleep(for: titlePoll)
                do {
                    job = try await api.titleJob(run: id)
                } catch let e as APIError where e.httpStatus == 404 {
                    // The control plane forgot the job: it restarted.
                    throw APIError.transport("The control plane restarted; try again.")
                }
            }
            guard job.state == .done, let title = job.title else { throw APIError.transport(job.message ?? "The agent wrote no title.") }
            titled(id, title)
        } catch {
            toasts.error("Could not write a new title", error)
        }
    }

    /// Pin a repo to the top of the repo menu, or unpin it: shown at once, undone if saving fails.
    public func togglePinned(_ repo: String) async {
        let before = added ?? []
        var next = before
        if next.remove(repo) == nil { next.insert(repo) }
        added = next
        do {
            try await saveAdded(Array(next))
        } catch {
            added = before
            toasts.error(before.contains(repo) ? "Could not unpin" : "Could not pin", error)
        }
    }

    public func saveAdded(_ names: [String]) async throws {
        added = Set(try await api.saveAddedRepos(names))
    }

    /// Repos chosen before identities existed are stored by folder name; convert them once per org.
    private func migrateAdded(_ added: [String], workers: [Worker]) async {
        guard !migratedAdded, !added.isEmpty else { return }
        switch RepoMigration.migrate(added: added, workers: workers) {
        case .notYet:
            return
        case .unchanged:
            migratedAdded = true
        case .changed(let next):
            migratedAdded = true
            // If it doesn't save, the old names stand, as they did before.
            try? await saveAdded(next)
        }
    }

    // MARK: Machines

    public func requestUpdate(_ w: Worker) async {
        do {
            try await api.requestUpdate(worker: w.id)
            toasts.show("\(w.displayName) will update", detail: "It pulls, rebuilds and restarts as soon as it has no running tasks.")
            await refresh()
        } catch {
            toasts.error("Could not request the update", error)
        }
    }

    public func remove(_ w: Worker) async {
        do {
            try await api.removeWorker(w.id)
            toasts.show("Removed \(w.displayName)")
            await refresh()
        } catch {
            toasts.error("Could not remove the machine", error)
        }
    }

    // MARK: Orgs

    /// Act in another of the user's orgs: everything on screen is per org.
    public func switchOrg(_ id: String) {
        defaults.set(id, forKey: Self.orgKey)
        orgID = id
        api.backend.setOrg(id)
        workers = []
        runs = []
        archived = nil
        pending = []
        members = []
        membersFor = ""
        projects.reset()
        added = nil
        setup = nil
        loaded = false
        conn = .connecting
        beats = [:]
        runStates = [:]
        cpu = [:]
        primed = false
        migratedAdded = false
        Task { await refresh(retry: false) }
    }

    /// Signing out: the next person to sign in here starts in their own first org.
    public func forgetOrg() { Self.forgetOrg(in: defaults) }

    /// The same with no store open, before someone else signs in.
    public static func forgetOrg(in defaults: UserDefaults) { defaults.removeObject(forKey: orgKey) }

    public func reloadMembers() async { await loadMembers(force: true) }

    public func renameOrg(_ name: String) async throws {
        guard let org else { return }
        try await api.renameOrg(org.id, name: name)
        await refresh()
    }
}

/// How the sidebar groups threads: a port of web/src/lib/sf/ui/RunList.svelte's derived state. Each
/// thread is in one place: Needs you, else Pinned, else Running, else by project or time.
public struct SidebarSections: Sendable {
    public struct Group: Sendable, Identifiable {
        public var label: String
        public var runs: [RunSummary]
        public var id: String { label }
    }

    /// Something that needs you, and its thread: nil for a machine's, or one too old for the list.
    public struct Need: Sendable, Identifiable {
        public var item: InboxItem
        public var run: RunSummary?
        public var id: String { item.id }
    }

    /// An agent waiting for an answer, then one that's stuck, then finished work; newest first.
    public var needs: [Need] = []
    /// In the order they were pinned.
    public var pinned: [RunSummary] = []
    /// Waiting on a command, running, then queued.
    public var running: [RunSummary] = []
    /// Scheduled for later, the soonest first.
    public var upcoming: [RunSummary] = []
    public var groups: [Group] = []
    public var snoozed: [RunSummary] = []
    /// The repo most runs are in; rows from any other repo say which one.
    public var homeRepo = ""
    /// Teammates' tasks, for the Team tab's count.
    public var theirs = 0
    /// By project: one group per repo (pinned threads aside), the latest first.
    public var projects: [ProjectGroup] = []
    /// No threads at all, snoozed ones aside.
    public var isEmpty = true

    /// Needs you shows this many until "Show N more".
    public static let needsShown = 5

    /// The rows Needs you shows: the first few, and the open thread wherever it is.
    public func visibleNeeds(showAll: Bool, openID: String?) -> [Need] {
        showAll ? needs : needs.enumerated().filter { $0.offset < Self.needsShown || $0.element.id == openID }.map(\.element)
    }

    private var top: [RunSummary] { needs.compactMap(\.run) + pinned + running }
    /// Top to bottom, as the sidebar shows them (snoozed aside).
    public var order: [RunSummary] { top + upcoming + groups.flatMap(\.runs) }

    /// Top to bottom as the list By project shows them: hidden and folded groups leave theirs out.
    public func projectOrder(hidden: Set<String>, folded: Set<String>, showAll: Set<String>, openID: String?) -> [RunSummary] {
        top + projects.filter { !hidden.contains($0.repo) }
            .flatMap { $0.visible(showAll: showAll.contains($0.repo), folded: folded.contains($0.repo), openID: openID) }
    }

    /// Threads waiting on you first, then running, then queued, then those scheduled for later.
    static func rank(_ r: RunSummary, now: Date) -> Int {
        if r.pendingApprovals > 0 { return 0 }
        if r.threadStatus == .running { return 1 }
        return r.run.isScheduled(now: now) ? 3 : 2
    }

    /// `inbox` is yours whichever of Mine and Team is chosen. `opened` is the item whose thread you have
    /// open (`InboxStore.opened`): it keeps its place once it's seen, until it moves on (you replied,
    /// snoozed or archived it).
    public init(runs all: [RunSummary], inbox: [InboxItem] = [], opened: InboxItem? = nil, userID: String?, teamScope: Bool, filtering: Bool, now: Date, calendar: Calendar = .current) {
        let scoped = filtering && !teamScope ? all.filter { $0.run.createdBy == userID } : all
        let awake = scoped.filter { !$0.isSnoozed(now: now) }
        snoozed = scoped.filter { $0.isSnoozed(now: now) }.sorted { ($0.run.snoozedUntil ?? now) < ($1.run.snoozedUntil ?? now) }
        theirs = filtering ? all.filter { $0.run.createdBy != userID && !$0.isSnoozed(now: now) }.count : 0

        var counts: [String: Int] = [:]
        for r in awake { counts[r.run.repo, default: 0] += 1 }
        homeRepo = counts.max { ($0.value, $1.key) < ($1.value, $0.key) }?.key ?? ""

        isEmpty = awake.isEmpty
        let byID = Dictionary(all.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        needs = inbox.map { Need(item: $0, run: byID[$0.id]) }
        if let opened, !inbox.contains(where: { $0.id == opened.id }), let r = byID[opened.id], !r.isLive, !r.isSnoozed(now: now) {
            needs.append(Need(item: opened, run: r))
        }
        needs.sort { a, b in
            let (ua, ub) = (InboxStore.urgency(a.item), InboxStore.urgency(b.item))
            return ua != ub ? ua < ub : a.item.since > b.item.since
        }
        let needIDs = Set(needs.map(\.id))

        let free = awake.filter { !needIDs.contains($0.id) }
        pinned = free.filter { $0.run.pinnedAt != nil }.sorted { ($0.run.pinnedAt ?? now) < ($1.run.pinnedAt ?? now) }
        let rest = free.filter { $0.run.pinnedAt == nil }

        // Threads waiting on you first, then running, then queued, then those scheduled for later (soonest first).
        func rank(_ r: RunSummary) -> Int { Self.rank(r, now: now) }
        let live = rest.filter(\.isLive).enumerated().sorted { a, b in
            let (ra, rb) = (rank(a.element), rank(b.element))
            if ra != rb { return ra < rb }
            if ra == 3, let x = a.element.run.startAt, let y = b.element.run.startAt, x != y { return x < y }
            return a.offset < b.offset
        }.map(\.element)
        running = live.filter { !$0.run.isScheduled(now: now) }
        upcoming = live.filter { $0.run.isScheduled(now: now) }

        for r in rest where !r.isLive {
            let label = Format.dayGroup(r.lastActivityAt, now: now, calendar: calendar).rawValue
            if groups.last?.label == label {
                groups[groups.count - 1].runs.append(r)
            } else {
                groups.append(Group(label: label, runs: [r]))
            }
        }
        projects = ProjectGroup.make(
            awake.filter { $0.run.pinnedAt == nil || needIDs.contains($0.id) },
            listed: { !needIDs.contains($0.id) && (!$0.isLive || $0.run.isScheduled(now: now)) },
            now: now
        )
    }

    /// Search covers title, repo and machine (its id and its name), and archived tasks once their
    /// list has been opened. `workerName` turns a machine id into the name people see.
    public static func matches(query: String, runs: [RunSummary], archived: [RunSummary]?, workerName: (String?) -> String = { _ in "" }) -> [RunSummary] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return [] }
        return (runs + (archived ?? [])).filter { r in
            [r.run.title ?? "", r.run.task, Format.repoLabel(r.run.repo), r.run.workerID ?? "", workerName(r.latestWorkerID)].contains { $0.lowercased().contains(q) }
        }
    }
}
