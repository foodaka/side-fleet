import Foundation
import Observation

/// A conversation: the root run plus its follow-ups, each streamed into a turn. A port of `Thread` from
/// web/src/lib/sf/thread.svelte.ts.
@MainActor
@Observable
public final class ThreadStore {
    public internal(set) var turns: [Turn] = []
    public private(set) var error: String?
    public private(set) var loaded = false
    /// The control plane says there is no such thread (or not one you may see), rather than being out of reach.
    public private(set) var missing = false
    /// Runs from `/thread` before `turns` finishes building off-screen, so the header paints at once.
    private var headerRuns: [Run] = []

    /// A run that was live just ended; lists and machine slots have changed.
    @ObservationIgnored public var onRunEnded: (@MainActor () -> Void)?

    @ObservationIgnored private let api: API
    @ObservationIgnored private var tasks: [String: Task<Void, Never>] = [:]
    @ObservationIgnored private var disposed = false
    @ObservationIgnored private var pendingLive: [String: RunEvent] = [:]
    @ObservationIgnored private var flushing = false
    /// The last stored event each run has shown, to pick its stream up from.
    @ObservationIgnored private var lastSeq: [String: Int] = [:]
    @ObservationIgnored private let liveInterval: Duration
    @ObservationIgnored private let retryAfter: Duration

    /// `assistant_live` can come in fast; the view only needs a few redraws a second.
    public init(api: API, liveInterval: Duration = .milliseconds(100), retryAfter: Duration = .milliseconds(1500)) {
        self.api = api
        self.liveInterval = liveInterval
        self.retryAfter = retryAfter
    }

    public var runs: [Run] { turns.isEmpty ? headerRuns : turns.map(\.run) }
    public var root: Run? { runs.first }
    public var latest: Run? { runs.last }
    public var live: Bool { latest?.status.isLive ?? false }
    /// Tool calls waiting for someone's OK right now: the header says "Waiting for approval".
    public var held: Int {
        guard live else { return 0 }
        return turns.reduce(0) { n, t in
            n + t.items.filter { if case .approval(let a) = $0 { return a.status == "pending" } else { return false } }.count
        }
    }
    /// The message being worked on: the running one, else the latest (messages can wait behind it).
    public var current: Run? { runs.last { $0.status == .running } ?? latest }
    public var branch: String? { turns.last { $0.branch != nil }?.branch }
    public var machine: String? { turns.last { $0.machine != nil }?.machine ?? runs.last { $0.workerID != nil }?.workerID }
    public var hasSession: Bool { runs.contains { $0.sessionID != nil } }
    /// No session to continue (the agent was signed out, or its machine restarted, before it got going):
    /// a reply starts a new one with the conversation so far, as switching agents does.
    public var fresh: Bool { latest != nil && !hasSession && !live }

    /// Everything the thread has changed: the latest turn that changed anything knows the total.
    public var changes: DiffSet? {
        guard let t = turns.last(where: { $0.turnDiff != nil }) else { return nil }
        return t.totalDiff ?? t.turnDiff
    }

    /// How full the session's context is, after the latest message its agent finished.
    public var context: (agent: AgentID, fill: ContextFill?)? {
        guard let t = turns.last(where: { $0.run.kind == .agent && $0.result != nil }) else { return nil }
        return (t.run.agent, t.result?.context)
    }

    /// Whether this run is a message waiting for an earlier one to finish.
    public func isWaiting(_ id: String) -> Bool {
        guard let i = turns.firstIndex(where: { $0.run.id == id }), i > 0, turns[i].run.status == .queued else { return false }
        return turns[..<i].contains { $0.run.status.isLive }
    }

    /// Whether this failed turn can be sent again with one click.
    public func canRetry(_ turn: Turn) -> Bool {
        let r = turn.run
        return !live
            && latest?.id == r.id
            && r.kind == .agent
            && r.status == .failed
            && !r.task.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && r.images.isEmpty
    }

    /// The previous turn that ran the agent, to tell what this one changed.
    public func previousAgentTurn(before index: Int) -> Turn? {
        turns[..<index].last { $0.run.kind == .agent }
    }

    /// The latest finished turn: what a fork from the sidebar continues from.
    public var forkTurn: Turn? {
        turns.last { [.succeeded, .failed, .stopped].contains($0.run.status) }
    }

    /// Queued or running messages behind the first, which stopping drops too.
    public var queuedCount: Int { max(0, turns.filter { $0.run.status.isLive }.count - 1) }

    public func load(_ id: String) async {
        // Fetch runs and stored events in parallel: runs paint the header at once, while events
        // build every turn off-screen so statuses never flash and the list doesn't jump.
        let api = api
        let retryAfter = retryAfter
        async let eventsFetch: [RunEvent]? = try? api.threadEvents(id)
        let fetchedRuns: [Run]
        do {
            fetchedRuns = try await api.thread(id)
        } catch {
            guard !Task.isCancelled else { return }
            // Loading again over a thread that shows: what's there stays.
            guard turns.isEmpty else { return }
            missing = (error as? APIError)?.httpStatus == 404
            self.error = error.localizedDescription
            loaded = true
            return
        }
        guard !disposed, !Task.isCancelled else { return }
        error = nil
        missing = false
        headerRuns = fetchedRuns

        var built = fetchedRuns.map(Turn.init(run:))
        var byRun: [String: Int] = [:]
        for (i, r) in fetchedRuns.enumerated() { byRun[r.id] = i }
        var lastSeqs = Array(repeating: -1, count: built.count)
        var sawTerminal = Array(repeating: false, count: built.count)
        var movedTo: [String] = []
        var refetchIDs: [String] = []

        func applyOffline(_ i: Int, _ ev: RunEvent) {
            for effect in built[i].apply(ev) {
                switch effect {
                case .adopt(let movedID):
                    if byRun[movedID] == nil { movedTo.append(movedID) }
                case .pullRequest(let pr):
                    if !built.isEmpty, built[0].run.pr == nil { built[0].run.pr = pr }
                case .refetchRun:
                    refetchIDs.append(built[i].run.id)
                }
            }
            if let seq = ev.seq, seq > lastSeqs[i] { lastSeqs[i] = seq }
            if ev.kind == "status", let raw = ev.payload["status"]?.string, RunStatus(raw: raw).isTerminal {
                sawTerminal[i] = true
            }
        }

        let batch = await eventsFetch
        guard !disposed, !Task.isCancelled else { return }

        if let batch {
            for ev in batch {
                if let i = byRun[ev.runID] { applyOffline(i, ev) }
            }
            // If a run finished between /thread/events and /thread, finish its tail off-screen.
            let incomplete = built.indices.filter { fetchedRuns[$0].status.isTerminal && !sawTerminal[$0] }
            if !incomplete.isEmpty {
                let tails = await collectEvents(for: incomplete.map { (built[$0].run.id, lastSeqs[$0]) }, api: api, retryAfter: retryAfter)
                guard !disposed, !Task.isCancelled else { return }
                for i in incomplete {
                    for ev in tails[built[i].run.id] ?? [] { applyOffline(i, ev) }
                }
            }
        } else {
            // Older control plane without /thread/events: replay finished turns in parallel off-screen.
            let terminal = built.indices.filter { fetchedRuns[$0].status.isTerminal }
            if !terminal.isEmpty {
                let replayed = await collectEvents(for: terminal.map { (built[$0].run.id, -1) }, api: api, retryAfter: retryAfter)
                guard !disposed, !Task.isCancelled else { return }
                for i in terminal {
                    for ev in replayed[built[i].run.id] ?? [] { applyOffline(i, ev) }
                }
            }
        }

        for i in built.indices {
            if fetchedRuns[i].status.isTerminal || built[i].run.status.isTerminal {
                if !built[i].run.status.isTerminal { built[i].run.status = fetchedRuns[i].status }
                built[i].activity = nil
                built[i].liveText = ""
            } else if fetchedRuns[i].status == .running && built[i].run.status == .queued {
                built[i].run.status = fetchedRuns[i].status
                built[i].run.workerID = built[i].run.workerID ?? fetchedRuns[i].workerID
                built[i].run.startedAt = built[i].run.startedAt ?? fetchedRuns[i].startedAt
                built[i].machine = built[i].machine ?? fetchedRuns[i].workerID
            }
        }

        // Commit all turns in one update, keeping any turns appended while history loaded.
        let extra = turns.filter { byRun[$0.run.id] == nil }
        turns = built + extra
        for i in built.indices {
            lastSeq[built[i].run.id] = lastSeqs[i]
            // Loaded again: the streams from last time make way for new ones.
            tasks.removeValue(forKey: built[i].run.id)?.cancel()
        }
        headerRuns = []
        loaded = true

        var justFinished = false
        for i in built.indices {
            if built[i].run.status.isLive {
                follow(built[i].run.id, wasLive: true, fromSeq: lastSeqs[i])
            } else if fetchedRuns[i].status.isLive {
                justFinished = true
            }
        }
        for moved in movedTo { Task { [weak self] in await self?.adopt(moved) } }
        for rid in refetchIDs {
            Task { [weak self] in
                if let run = try? await api.run(rid) { self?.update(rid) { $0.run.result = run.result } }
            }
        }
        if justFinished { onRunEnded?() }
    }

    private func collectEvents(for targets: [(id: String, fromSeq: Int)], api: API, retryAfter: Duration) async -> [String: [RunEvent]] {
        await withTaskGroup(of: (String, [RunEvent]).self) { group in
            for target in targets {
                group.addTask {
                    final class Box: @unchecked Sendable { var events: [RunEvent] = [] }
                    let box = Box()
                    await api.followRun(target.id, retryAfter: retryAfter, fromSeq: target.fromSeq, onEvent: { ev in
                        box.events.append(ev)
                    }, onReconnect: {})
                    return (target.id, box.events)
                }
            }
            var out: [String: [RunEvent]] = [:]
            for await (id, events) in group { out[id] = events }
            return out
        }
    }

    public func dispose() {
        disposed = true
        tasks.values.forEach { $0.cancel() }
        tasks = [:]
    }

    /// Off screen for a while: let go of the live streams. `reconnect` takes them up again.
    public func pause() {
        tasks.values.forEach { $0.cancel() }
        tasks = [:]
    }

    /// Open the live streams again from the last event shown: back from the background, where a phone
    /// cuts connections without a word and waiting for the silence to time out would show an old thread.
    public func reconnect() {
        guard !disposed, loaded else { return }
        for turn in turns where turn.run.status.isLive {
            tasks[turn.id]?.cancel()
            follow(turn.id, wasLive: true, fromSeq: lastSeq[turn.id] ?? -1)
        }
    }

    @discardableResult
    private func follow(_ id: String, wasLive: Bool, fromSeq: Int = -1) -> Task<Void, Never> {
        let api = api
        let retryAfter = retryAfter
        let task = Task { [weak self] in
            await api.followRun(id, retryAfter: retryAfter, fromSeq: fromSeq, onEvent: { ev in
                self?.receive(ev, runID: id)
            }, onReconnect: {
                self?.update(id) { $0.reconnecting = true }
            })
            guard !Task.isCancelled else { return }
            await MainActor.run {
                guard let self else { return }
                self.flushLive()
                if wasLive { self.onRunEnded?() }
            }
        }
        tasks[id] = task
        return task
    }

    private func update(_ id: String, _ change: (inout Turn) -> Void) {
        guard let i = turns.firstIndex(where: { $0.run.id == id }) else { return }
        change(&turns[i])
    }

    private func receive(_ ev: RunEvent, runID: String) {
        guard !disposed else { return }
        if ev.kind == "assistant_live" {
            pendingLive[runID] = ev
            scheduleFlush()
            return
        }
        // The stream it replaced may have had this one on its way.
        if let seq = ev.seq {
            guard seq > (lastSeq[runID] ?? -1) else { return }
            lastSeq[runID] = seq
        }
        // A stored event replaces the live text it was written from.
        pendingLive[runID] = nil
        apply(ev, runID: runID)
    }

    private func scheduleFlush() {
        guard !flushing else { return }
        flushing = true
        let interval = liveInterval
        Task { [weak self] in
            try? await Task.sleep(for: interval)
            self?.flushLive()
        }
    }

    private func flushLive() {
        flushing = false
        let pending = pendingLive
        pendingLive = [:]
        for (id, ev) in pending { apply(ev, runID: id) }
    }

    private func apply(_ ev: RunEvent, runID: String) {
        guard let i = turns.firstIndex(where: { $0.run.id == runID }) else { return }
        turns[i].reconnecting = false
        for effect in turns[i].apply(ev) {
            switch effect {
            case .adopt(let id):
                Task { [weak self] in await self?.adopt(id) }
            case .pullRequest(let pr):
                if !turns.isEmpty { turns[0].run.pr = pr }
            case .refetchRun:
                let api = api
                Task { [weak self] in
                    if let run = try? await api.run(runID) { self?.update(runID) { $0.run.result = run.result } }
                }
            }
        }
    }

    private func adopt(_ id: String) async {
        guard !turns.contains(where: { $0.run.id == id }), let run = try? await api.run(id) else { return }
        guard !disposed, !turns.contains(where: { $0.run.id == id }) else { return }
        append(run)
    }

    private func append(_ run: Run) {
        turns.append(Turn(run: run))
        follow(run.id, wasLive: true)
    }

    // MARK: Actions

    /// Send a follow-up on the same session. While a message runs, it waits behind it. With another
    /// agent the thread switches to it.
    public func reply(_ text: String, permission: String?, images: [AttachedImage] = [], agent: (AgentID, String)? = nil, effort: String? = nil) async throws {
        guard let root else { return }
        var body: [String: JSONValue] = ["task": .string(text)]
        if let permission, !permission.isEmpty { body["permission_mode"] = .string(permission) }
        // "" goes back to the agent's default; absent keeps the thread's.
        if let effort { body["effort"] = .string(effort) }
        if let agent {
            body["agent"] = .string(agent.0.rawValue)
            body["model"] = .string(agent.1)
        }
        if !images.isEmpty { body["images"] = .array(images.map(\.payload)) }
        let id = try await api.sendMessage(root: root.id, body: .object(body))
        append(try await api.run(id))
    }

    /// Put the files back to how they were before `runID` started; the session carries on.
    public func restore(_ runID: String) async throws {
        append(try await api.run(try await api.restore(run: runID)))
    }

    /// Merge the thread's branch into its room's branch.
    public func integrate() async throws {
        guard let root else { return }
        append(try await api.run(try await api.integrate(run: root.id)))
    }

    /// Push the branch and open a pull request for it (or update the open one).
    public func openPR(_ options: PROptions = PROptions()) async throws {
        guard let root else { return }
        append(try await api.run(try await api.openPR(root: root.id, options: options)))
    }

    /// Merge the open pull request on GitHub, from the thread's machine.
    public func mergePR(_ method: MergeMethod) async throws {
        guard let root else { return }
        append(try await api.run(try await api.mergePR(root: root.id, method: method)))
    }

    /// A message since the last push (or opening) changed files: push before merging.
    public var unpushed: Bool {
        let last = turns.lastIndex { $0.run.kind == .pr && $0.run.status == .succeeded } ?? -1
        return turns.dropFirst(last + 1).contains { ($0.run.kind == .agent || $0.run.kind == .restore) && ($0.turnDiff?.fileCount ?? 0) > 0 }
    }

    /// Have the machine look at the pull request again now rather than in a few minutes.
    public func checkPR() async throws {
        guard let root else { return }
        try await api.checkPR(root: root.id)
    }

    /// Stop everything: drop the waiting messages first so none starts once the running one ends.
    public func stop() async throws {
        for run in runs.filter({ $0.status.isLive }).reversed() { try await api.stop(run: run.id) }
    }

    /// Send now: stop the running message so the waiting ones go next, in the same session.
    public func interrupt() async throws {
        for run in runs where run.status == .running { try await api.stop(run: run.id) }
    }

    /// Start a task scheduled for later right away.
    public func startNow(_ id: String) async throws {
        let run = try await api.startNow(run: id)
        update(id) { $0.run.startAt = run.startAt }
    }

    /// Drop one waiting message.
    public func cancel(_ id: String) async throws { try await api.stop(run: id) }

    /// Approve or deny a tool call the agent is waiting on. The event stream confirms it.
    public func decide(_ item: ApprovalItem, approve: Bool) async throws {
        let d = try await api.decide(run: item.runID, approval: item.id, approve: approve)
        update(item.runID) { $0.setStatus(item.id, status: d.status, decidedBy: d.decidedBy, message: d.message) }
    }

    /// Approve a call a policy held and stop asking about exactly this action, in its repo or for its
    /// agent. Answers with the narrow policy it added.
    @discardableResult
    public func alwaysAllow(_ item: ApprovalItem, scope: AlwaysScope) async throws -> PolicyRef? {
        let r = try await api.alwaysAllow(approval: item.id, scope: scope)
        let d = r.approval
        update(item.runID) { $0.setStatus(item.id, status: d?.status ?? "approved", decidedBy: d?.decidedBy, message: d?.message) }
        return r.policy
    }
}

/// An image attached to a task or reply.
public struct AttachedImage: Sendable, Hashable, Identifiable {
    public let id: UUID
    public var name: String
    public var mediaType: String
    public var data: Data

    public init(name: String, mediaType: String, data: Data) {
        id = UUID()
        self.name = name
        self.mediaType = mediaType
        self.data = data
    }

    var payload: JSONValue { ["media_type": .string(mediaType), "data": .string(data.base64EncodedString())] }
}

/// What the control plane accepts (raster only: an SVG could run script), with its limits.
public enum Attachments {
    public static let types = ["image/png", "image/jpeg", "image/gif", "image/webp"]
    public static let maxCount = 8
    public static let maxBytes = 10 * 1024 * 1024
    public static let maxTotalBytes = 40 * 1024 * 1024

    /// Adds what fits and says why the rest didn't.
    public static func add(_ new: [AttachedImage], to items: inout [AttachedImage]) -> [String] {
        var skipped: [String] = []
        for image in new {
            let name = image.name.isEmpty ? nil : image.name
            if !types.contains(image.mediaType) {
                skipped.append("\(name ?? "That file") is not a PNG, JPEG, GIF or WebP image")
            } else if image.data.count > maxBytes {
                skipped.append("\(name ?? "That image") is over 10 MB")
            } else if items.count >= maxCount {
                skipped.append("At most \(maxCount) images per message")
            } else if items.reduce(image.data.count, { $0 + $1.data.count }) > maxTotalBytes {
                skipped.append("The images add up to more than 40 MB")
            } else {
                items.append(image)
            }
        }
        var seen = Set<String>()
        return skipped.filter { seen.insert($0).inserted }
    }
}
