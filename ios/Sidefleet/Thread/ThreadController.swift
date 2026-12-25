import Observation
import SidefleetKit
import SwiftUI

struct ReviewRequest: Identifiable {
    /// "all", or one message's run id.
    var scope: String
    var focus: String?
    var id: String { scope + (focus ?? "") }
}

struct ForkRequest: Identifiable {
    var run: Run
    var hasFiles: Bool
    var id: String { run.id }
}

/// An open thread and everything you can do to it. One object the views share, so a new token of text
/// redraws the message it belongs to and nothing else.
@MainActor
@Observable
final class ThreadController {
    let id: String
    let thread: ThreadStore
    let reply: ReplyModel
    @ObservationIgnored let stores: Stores

    var review: ReviewRequest?
    var forking: ForkRequest?
    var prSheet = false
    var askingStop = false
    var sheets = ThreadSheets()
    /// What's marked Viewed or folded in the review: kept while the thread is open.
    var reviewState = ReviewState()
    private(set) var openingPR = false
    /// Bumps to put the cursor in the reply box.
    private(set) var focusReply = 0
    /// Names the header shows that the thread itself doesn't carry.
    private(set) var forkedFromTitle: String?
    private(set) var roomName: String?

    init(id: String, stores: Stores) {
        self.id = id
        self.stores = stores
        thread = ThreadStore(api: stores.api)
        reply = ReplyModel(thread: thread, toasts: stores.toasts)
        reply.text = stores.drafts[id]
        stores.openThreads.setObject(self, forKey: id as NSString)
        thread.onRunEnded = { [fleet = stores.fleet] in Task { await fleet.refresh() } }
    }

    private var fleet: FleetStore { stores.fleet }
    var root: Run? { thread.root }
    var rootID: String { root?.id ?? id }
    var summary: RunSummary? { fleet.runs.first { $0.id == rootID } ?? fleet.archived?.first { $0.id == rootID } }
    var title: String { root.map { fleet.topic($0) } ?? summary.map { fleet.topic($0.run) } ?? "" }
    /// Someone else's task: it runs on their machine, so you watch it and can continue it on yours.
    var theirs: Bool { root.map { fleet.othersRun($0.createdBy) } ?? false }
    var machineOnline: Bool { host?.online ?? false }
    var host: Worker? { fleet.workers.first { $0.id == thread.machine } }
    var machineName: String { thread.machine.map { fleet.workerName($0) } ?? "its machine" }
    /// The list's copy is re-checked by the machine, the thread's is set the moment one opens.
    var pr: PullRequest? { summary?.run.pr ?? root?.pr }
    /// The thread's machine runs a Sidefleet that leaves files out, writes the pull request and merges.
    var canManagePRs: Bool { host?.capabilities.canManagePRs ?? false }
    var prDismissed: Bool { stores.dismissedPRs.isDismissed(rootID) }
    var showsPR: Bool {
        guard !thread.turns.isEmpty, thread.branch != nil else { return false }
        let pushing = thread.live && thread.current?.kind == .pr
        return ((thread.changes?.fileCount ?? 0) > 0 || pr != nil) && (!thread.live || pr != nil || pushing)
    }

    // MARK: Opening and coming back

    func open() async {
        if thread.loaded, !thread.runs.isEmpty {
            // Back on this screen: the streams were let go of.
            thread.reconnect()
            await catchUp()
            return
        }
        await thread.load(id)
        reply.syncFromThread()
        guard thread.loaded, let root else { return }
        if let from = root.forkedFrom, let t = try? await stores.api.thread(from) { forkedFromTitle = t.first?.topic }
        if let room = root.roomID, let detail = try? await stores.api.room(room) { roomName = detail.room.name }
        // Opening your thread looks at its open pull request again, so its checks are fresh.
        if !theirs, pr?.isOpen == true { try? await thread.checkPR() }
    }

    /// Messages sent from another device show up here too.
    func catchUp() async {
        guard thread.loaded, let n = summary?.followUps, n + 1 > thread.runs.count else { return }
        await thread.load(rootID)
        reply.syncFromThread()
    }

    func leave() {
        thread.pause()
        saveDraft()
    }

    func saveDraft() { stores.drafts[id] = reply.text }

    // MARK: Talking

    func send() {
        guard reply.canSend else { return }
        Haptics.tap()
        Task {
            await reply.send()
            saveDraft()
            await fleet.refresh()
        }
    }

    func ask(_ text: String) {
        add(text)
        focusReply += 1
    }

    /// Under what you've written, never over it.
    func add(_ text: String) {
        reply.text = [reply.text, text].filter { !$0.isEmpty }.joined(separator: "\n\n")
        saveDraft()
    }

    func sendNow() { attempt("Could not interrupt") { try await self.thread.interrupt() } }

    func cancel(_ run: String) { attempt("Could not cancel") { try await self.thread.cancel(run) } }

    func startNow(_ run: String) {
        attempt("Could not start it") {
            try await self.thread.startNow(run)
            await self.fleet.refresh()
        }
    }

    /// Stopping asks first, unless you said not to.
    func askStop() {
        if stores.prefs.confirmStop { askingStop = true } else { stop() }
    }

    func stop() {
        reply.stopping = true
        Haptics.warning()
        Task {
            do { try await thread.stop() } catch { stores.toasts.error("Could not stop", error) }
            reply.stopping = false
        }
    }

    func retry(_ run: Run) {
        attempt("Could not send again") {
            try await self.thread.reply(run.task, permission: run.permissionMode, agent: (run.agent, run.model), effort: run.effort)
            await self.fleet.refresh()
        }
    }

    func restore(_ run: String) {
        attempt("Could not restore") {
            try await self.thread.restore(run)
            await self.fleet.refresh()
        }
    }

    func fork(_ turn: Turn) { forking = ForkRequest(run: turn.run, hasFiles: turn.hasSnapshot) }

    func forkLatest() {
        if let t = thread.forkTurn { fork(t) } else { stores.toasts.show("Nothing to fork yet", detail: "Fork once the first message has finished.") }
    }

    func choose(_ item: ApprovalItem, _ choice: ApprovalChoice) async throws {
        switch choice {
        case .approve: try await thread.decide(item, approve: true)
        case .deny: try await thread.decide(item, approve: false)
        case .always(let scope):
            if let policy = try await thread.alwaysAllow(item, scope: scope) { stores.toasts.show("Allowed, and won’t ask again", detail: policy.name) }
        }
        await fleet.refresh()
    }

    // MARK: The pull request

    func openPR(_ options: PROptions) async -> Bool {
        openingPR = true
        stores.dismissedPRs.restore(rootID)
        defer { openingPR = false }
        do {
            try await thread.openPR(options)
            Haptics.success()
            await fleet.refresh()
            return true
        } catch {
            stores.toasts.error(pr?.isOpen == true ? "Could not push the changes" : "Could not open a pull request", error)
            return false
        }
    }

    func merge(_ method: MergeMethod) {
        attempt("Could not merge") {
            try await self.thread.mergePR(method)
            Haptics.success()
            await self.fleet.refresh()
        }
    }

    func checkPR() {
        attempt("Could not check it") {
            try await self.thread.checkPR()
            self.stores.toasts.show("Checking the pull request again", detail: "\(self.machineName) looks at it on GitHub; what it finds shows here within a minute.")
        }
    }

    func dismissPR() {
        let id = rootID, dismissed = stores.dismissedPRs
        dismissed.dismiss(id)
        stores.toasts.show("Pull request card hidden", detail: "Show it again from the menu.", actionTitle: "Undo") { dismissed.restore(id) }
    }

    private func attempt(_ failure: String, _ body: @escaping () async throws -> Void) {
        Task { do { try await body() } catch { stores.toasts.error(failure, error) } }
    }
}
