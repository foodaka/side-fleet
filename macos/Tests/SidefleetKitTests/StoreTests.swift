import Foundation
import XCTest
@testable import SidefleetKit

/// The stores against the demo backend: the same routes and events as a control plane.
@MainActor
final class StoreTests: XCTestCase {
    private func defaults() -> UserDefaults {
        let name = "sf-test-\(UUID().uuidString)"
        let d = UserDefaults(suiteName: name)!
        d.removePersistentDomain(forName: name)
        return d
    }

    private func world() -> (API, FleetStore, PrefsStore, UserDefaults) {
        let api = API(backend: DemoBackend(speed: 50))
        let d = defaults()
        return (api, FleetStore(api: api, toasts: ToastCenter(), defaults: d), PrefsStore(defaults: d), d)
    }

    private func eventually(_ what: String, timeout: TimeInterval = 10, _ check: () -> Bool) async {
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            if check() { return }
            try? await Task.sleep(for: .milliseconds(20))
        }
        XCTFail("never happened: \(what)")
    }

    /// What the machine saw on GitHub reaches the list, and an open one can be checked again.
    func testPullRequestDetails() async throws {
        let (api, fleet, _, _) = world()
        await fleet.refresh()
        let pr = try XCTUnwrap(fleet.runs.first { $0.id == "demo-coupons" }?.run.pr)
        XCTAssertEqual(pr.stateLabel, "Open")
        XCTAssertEqual(pr.base, "main")
        XCTAssertEqual(pr.review, "changes_requested")
        XCTAssertTrue(pr.conflicts)
        XCTAssertEqual(pr.checks?.summary, "1 of 5 checks failed: test · 1 still running")
        XCTAssertEqual(pr.checks?.failing.first?.url, "https://github.com/acme/storefront/actions/runs/1")
        try await api.checkPR(root: "demo-coupons")
        do {
            try await api.checkPR(root: "demo-json")
            XCTFail("a merged pull request isn't checked")
        } catch {}

        // Older machines report only the link, number and state.
        XCTAssertEqual(PRChecks(passed: 4, failed: 0, pending: 0).summary, "All 4 checks passed")
        XCTAssertEqual(PRChecks(passed: 0, failed: 0, pending: 1).summary, "1 of 1 check still running")
        XCTAssertEqual(PullRequest(url: "u", number: 1, state: "open", draft: true).stateLabel, "Draft")
    }

    /// The Pull requests screen: groups, search, filters and what each machine says.
    func testPullRequestsScreen() async throws {
        let api = API(backend: DemoBackend(speed: 50))
        let store = PullRequestsStore(api: api)
        try await store.refresh()
        XCTAssertEqual(store.groups.map(\.title), ["Open", "Merged and closed"])
        XCTAssertEqual(store.groups[0].prs.map(\.number), [131, 134, 52, 120], "recently updated first")
        XCTAssertEqual(store.notes, ["macbook-pro needs an update to list pull requests."])
        let coupons = try XCTUnwrap(store.page?.prs.first { $0.number == 131 })
        XCTAssertEqual(coupons.threadID, "demo-coupons")

        store.query = "#88"
        XCTAssertEqual(store.filtered.map(\.number), [88])
        store.query = "cart-server"
        XCTAssertEqual(store.filtered.map(\.number), [120])
        store.query = ""
        store.failing = true
        XCTAssertEqual(store.filtered.map(\.number), [131])
        XCTAssertEqual(store.filterCount, 1)
        store.clearFilters()
        store.hideDrafts = true
        store.show = .open
        XCTAssertEqual(store.groups.map(\.title), ["Open"])
        XCTAssertFalse(store.filtered.contains { $0.draft })
        store.clearFilters()
        store.show = .all
        store.sort = .size
        XCTAssertEqual(store.filtered.first?.number, 120)
        store.repo = "acme/docs"
        XCTAssertEqual(store.filtered.map(\.number), [52])
    }

    /// Options go with a pull request; merging the open one marks it merged.
    func testOpeningWithOptionsAndMerging() async throws {
        let api = API(backend: DemoBackend(speed: 50))
        let thread = ThreadStore(api: api, liveInterval: .milliseconds(1), retryAfter: .milliseconds(50))
        await thread.load("demo-checkout")
        try await thread.openPR(PROptions(title: "Fix the flaky checkout test", draft: true, exclude: ["tests/e2e/checkout.spec.ts"]))
        await eventually("the pull request opens") { thread.root?.pr?.isOpen == true }
        let note = thread.turns.last?.items.compactMap { if case .note(let n) = $0 { n.text } else { nil } }.last
        XCTAssertEqual(note, "Opened draft pull request #\(thread.root?.pr?.number ?? 0): left out tests/e2e/checkout.spec.ts")
        // Pushed once the run that pushed it has finished.
        await eventually("the push finishes") { thread.latest?.status == .succeeded }
        XCTAssertFalse(thread.unpushed)

        let coupons = ThreadStore(api: api, liveInterval: .milliseconds(1), retryAfter: .milliseconds(50))
        await coupons.load("demo-coupons")
        try await coupons.mergePR(.rebase)
        XCTAssertEqual(coupons.latest?.kind, .merge)
        XCTAssertEqual(coupons.latest?.task, "Rebase and merge pull request #131")
        await eventually("it merges") { coupons.root?.pr?.state == "merged" }
        do {
            try await coupons.mergePR(.squash)
            XCTFail("nothing open to merge")
        } catch {}
    }

    /// A thread with a command waiting for someone's OK says so in its header, until it's answered.
    func testAHeldCommandShowsAsWaitingForApproval() async throws {
        let api = API(backend: DemoBackend(speed: 50))
        let thread = ThreadStore(api: api, liveInterval: .milliseconds(1), retryAfter: .milliseconds(50))
        await thread.load("demo-rate")
        await eventually("the hold arrives") { thread.held == 1 }
        let pending = thread.turns.flatMap(\.items).compactMap { if case .approval(let a) = $0, a.status == "pending" { a } else { nil } }.first
        let item = try XCTUnwrap(pending)
        try await thread.decide(item, approve: true)
        await eventually("answered") { thread.held == 0 }
        let finished = ThreadStore(api: api, liveInterval: .milliseconds(1), retryAfter: .milliseconds(50))
        await finished.load("demo-checkout")
        XCTAssertEqual(finished.held, 0, "nothing held in a finished task")
    }

    func testTheHeadingWalksThroughItsVerbsUntilThereIsATask() {
        let (_, fleet, prefs, d) = world()
        let model = NewTaskModel(fleet: fleet, prefs: prefs, defaults: d)
        XCTAssertEqual(model.heading, "What should we run?")
        model.advanceVerb()
        XCTAssertEqual(model.heading, "What should we investigate?")
        for _ in 1..<NewTaskModel.headingVerbs.count { model.advanceVerb() }
        XCTAssertEqual(model.heading, "What should we run?", "it comes round again")
        model.advanceVerb()
        model.advanceVerb()
        model.task = "Fix the flaky login test"
        model.advanceVerb()
        XCTAssertEqual(model.heading, "What should we run?", "typing puts it back")
    }

    func testATaskForASuspendedAgentSaysWhyItWaits() async throws {
        let (api, fleet, prefs, d) = world()
        d.set("codex", forKey: "sidefleet_agent")
        _ = try await api.suspendAgent("ag-mac-codex", reason: "Pushed to main twice", revokeCredentials: false, cancelRunning: false)
        await fleet.refresh()
        XCTAssertEqual(fleet.suspendedAgent(on: "mac-mini", kind: .codex)?.id, "ag-mac-codex")
        XCTAssertNil(fleet.suspendedAgent(on: "mac-mini", kind: .claude), "Claude Code there still works")

        // The composer warns before the task is sent.
        let model = NewTaskModel(fleet: fleet, prefs: prefs, defaults: d)
        model.syncSelection()
        model.pick(repo: "github.com/acme/docs")
        model.task = "Fix the broken links"
        XCTAssertEqual(model.suspended?.agent.id, "ag-mac-codex")
        let warning = try XCTUnwrap(model.explanation(now: Date()).last).map(\.text).joined()
        XCTAssertEqual(warning, "Codex is suspended on Mac mini by ada, so this task would wait until it's reactivated.")
        XCTAssertTrue(model.canRun, "it can still be queued")

        // Its row and thread say who suspended it and why.
        let sent = await model.run()
        let id = try XCTUnwrap(sent)
        await fleet.refresh()
        let block = try XCTUnwrap(fleet.runs.first { $0.id == id }?.blocked)
        XCTAssertEqual(block.short, "Codex suspended on Mac mini")
        XCTAssertEqual(block.detail, "Suspended by ada: Pushed to main twice")
        XCTAssertEqual(block.agentID, "ag-mac-codex")

        // Reactivating it lets the task start.
        await fleet.reactivate(agentID: "ag-mac-codex", name: "Codex on mac-mini")
        XCTAssertNil(fleet.suspendedAgent(on: "mac-mini", kind: .codex))
        XCTAssertNil(model.suspended)
        await eventually("the task starts") { fleet.runs.first { $0.id == id }?.blocked == nil }
        let thread = ThreadStore(api: api, liveInterval: .milliseconds(1))
        await thread.load(id)
        await eventually("a machine takes it") { thread.turns.first?.run.status != .queued }
    }

    func testFleetLoadsAndDerives() async {
        let (_, fleet, _, _) = world()
        await fleet.refresh()
        XCTAssertEqual(fleet.conn, .ok)
        XCTAssertEqual(fleet.workers.count, 3)
        XCTAssertEqual(fleet.online.count, 2)
        XCTAssertEqual(fleet.running, 3)
        XCTAssertEqual(fleet.waitingApprovals, 2)
        XCTAssertEqual(fleet.composerRepos, ["github.com/acme/cli", "github.com/acme/docs", "github.com/acme/storefront"])
        XCTAssertEqual(fleet.org?.name, "Acme")
        XCTAssertTrue(fleet.isOwner)
        XCTAssertTrue(fleet.multi)
        XCTAssertEqual(fleet.cpu["mac-mini"]?.count, 1)
    }

    func testSidebarSections() async {
        let (_, fleet, _, _) = world()
        await fleet.refresh()
        let s = SidebarSections(runs: fleet.runs, userID: nil, teamScope: true, filtering: false, now: Date())
        XCTAssertTrue(s.needs.isEmpty, "no inbox, nothing needs you")
        XCTAssertEqual(s.running.first?.id, "demo-rate", "waiting on a command comes first")
        // A task back in the queue for a signed-out agent waits with the running ones.
        XCTAssertEqual(s.running.map(\.id), ["demo-rate", "demo-ledger", "demo-guide", "demo-signin"], "then running, then queued")
        XCTAssertEqual(s.upcoming.map(\.id), ["demo-audit"], "scheduled for later isn't running")
        XCTAssertEqual(s.snoozed.map(\.id), ["demo-review"])
        XCTAssertEqual(s.pinned.map(\.id), ["demo-images"], "pinned sits apart, at the top")
        XCTAssertFalse(s.groups.flatMap(\.runs).contains { $0.id == "demo-images" })
        XCTAssertEqual(s.order.first?.id, "demo-images")
        XCTAssertEqual(s.homeRepo, "github.com/acme/storefront")
        XCTAssertFalse(s.groups.isEmpty)
        XCTAssertFalse(s.groups.flatMap(\.runs).contains { $0.id == "demo-old" }, "archived stays out")
        XCTAssertEqual(SidebarSections.matches(query: "STRIPE", runs: fleet.runs, archived: nil).map(\.id), ["demo-stripe"])
        XCTAssertEqual(SidebarSections.matches(query: " ", runs: fleet.runs, archived: nil).count, 0)
        // A machine is found by the name people see, not only by its id.
        let onMini = SidebarSections.matches(query: "mac mini", runs: fleet.runs, archived: nil, workerName: fleet.workerName)
        XCTAssertFalse(onMini.isEmpty)
        XCTAssertTrue(onMini.allSatisfy { $0.latestWorkerID == "mac-mini" })
        XCTAssertEqual(fleet.workerName("mac-mini"), "Mac mini")
        XCTAssertEqual(fleet.workerName("gone"), "gone")
        XCTAssertEqual(fleet.workerName(nil), "")
    }

    /// The inbox's items, off the demo's stream.
    private func inbox(_ api: API) async -> InboxStore {
        let inbox = InboxStore(api: api)
        inbox.connect()
        await eventually("the inbox loads") { inbox.loaded }
        return inbox
    }

    private func sections(_ fleet: FleetStore, _ inbox: InboxStore) -> SidebarSections {
        SidebarSections(runs: fleet.runs, inbox: inbox.items, opened: inbox.opened, userID: nil, teamScope: true, filtering: false, now: Date())
    }

    func testNeedsYouComesFirstAndEachThreadIsInOnePlace() async {
        let (api, fleet, _, _) = world()
        await fleet.refresh()
        let inbox = await inbox(api)
        let s = sections(fleet, inbox)
        XCTAssertEqual(Set(s.needs.prefix(2).map(\.id)), ["demo-rate", "demo-ledger"], "an agent held up by a command first")
        XCTAssertEqual(s.needs.last?.id, "demo-checkout", "finished work last, though it isn't the oldest")
        XCTAssertEqual(Set(s.needs.map(\.id)), ["demo-rate", "demo-ledger", "demo-stripe", "demo-signin", "demo-checkout"])
        XCTAssertTrue(s.needs.allSatisfy { $0.run?.id == $0.id })
        XCTAssertEqual(s.running.map(\.id), ["demo-guide"], "those in Needs you aren't in Running too")
        for order in [s.order, s.projectOrder(hidden: [], folded: [], showAll: Set(s.projects.map(\.repo)), openID: nil)] {
            XCTAssertEqual(Set(order.map(\.id)).count, order.count, "each thread once")
            XCTAssertEqual(order.prefix(5).map(\.id), s.needs.map(\.id))
            XCTAssertEqual(Set(order.map(\.id)), Set(fleet.runs.filter { !$0.isSnoozed(now: Date()) }.map(\.id)), "and none left out")
        }
        // Yours, whichever of Mine and Team is chosen.
        let mine = SidebarSections(runs: fleet.runs, inbox: inbox.items, userID: "nobody", teamScope: false, filtering: true, now: Date())
        XCTAssertEqual(mine.needs.count, 5)
        XCTAssertTrue(mine.isEmpty)
        inbox.disconnect()
    }

    func testNeedsYouShowsTheFirstFew() async throws {
        let (_, fleet, _, _) = world()
        await fleet.refresh()
        let items: [InboxItem] = try (1...7).map { n in
            try JSONDecoder().decode(InboxItem.self, from: Data(#"{"id":"t\#(n)","title":"Task \#(n)","reason":"failed","label":"Failed","since":"2026-11-20T10:00:0\#(n)Z"}"#.utf8))
        }
        let s = SidebarSections(runs: fleet.runs, inbox: items, userID: nil, teamScope: true, filtering: false, now: Date())
        XCTAssertEqual(s.needs.map(\.id), ["t7", "t6", "t5", "t4", "t3", "t2", "t1"], "newest first")
        XCTAssertTrue(s.needs.allSatisfy { $0.run == nil }, "not in the list: shown all the same")
        XCTAssertEqual(s.visibleNeeds(showAll: false, openID: nil).map(\.id), ["t7", "t6", "t5", "t4", "t3"])
        XCTAssertEqual(s.visibleNeeds(showAll: false, openID: "t1").last?.id, "t1", "the open one is always shown")
        XCTAssertEqual(s.visibleNeeds(showAll: true, openID: nil).count, 7)
    }

    func testAnOpenedThreadKeepsItsPlaceUntilYouLeave() async {
        let (api, fleet, _, _) = world()
        await fleet.refresh()
        let inbox = await inbox(api)
        inbox.open("demo-checkout")
        await eventually("it's seen") { inbox.item(for: "demo-checkout") == nil }
        XCTAssertTrue(sections(fleet, inbox).needs.contains { $0.id == "demo-checkout" }, "its row doesn't move under the pointer")
        inbox.leave("demo-checkout")
        XCTAssertNotNil(inbox.opened, "still on it")

        // Snoozed while open: it goes where snoozed threads go.
        let r = fleet.runs.first { $0.id == "demo-checkout" }!
        await fleet.setSnoozed(r, until: Date().addingTimeInterval(3600))
        XCTAssertFalse(sections(fleet, inbox).needs.contains { $0.id == "demo-checkout" })
        await fleet.setSnoozed(r, until: nil)
        XCTAssertTrue(sections(fleet, inbox).needs.contains { $0.id == "demo-checkout" })

        inbox.leave("demo-guide")
        XCTAssertNil(inbox.opened)
        XCTAssertFalse(sections(fleet, inbox).needs.contains { $0.id == "demo-checkout" })
        inbox.open("demo-rate")
        XCTAssertNil(inbox.opened, "one holding a command stays anyway, until it's answered")
        XCTAssertNotNil(inbox.item(for: "demo-rate"))

        inbox.open("demo-stripe")
        XCTAssertNotNil(inbox.opened)
        await inbox.clearAll()
        XCTAssertNil(inbox.opened, "cleared with the rest")
        inbox.disconnect()
    }

    func testAnswersLeaveNeedsYouForRunning() async throws {
        let (_, fleet, _, _) = world()
        await fleet.refresh()
        let guide = try XCTUnwrap(fleet.runs.first { $0.id == "demo-guide" })
        XCTAssertTrue(guide.isLive)
        let item = try JSONDecoder().decode(InboxItem.self, from: Data(#"{"id":"demo-guide","title":"x","reason":"finished","label":"Finished, waiting for a reply","since":"2026-11-20T10:00:00Z"}"#.utf8))
        let s = SidebarSections(runs: fleet.runs, opened: item, userID: nil, teamScope: true, filtering: false, now: Date())
        XCTAssertTrue(s.needs.isEmpty, "replied to while open: running again")
        XCTAssertTrue(s.running.contains { $0.id == "demo-guide" })
        XCTAssertEqual(InboxStore.shortLabel(item), "Finished")
        XCTAssertEqual(InboxStore.inkTone("approval_needed"), .queue)
        XCTAssertEqual(InboxStore.inkTone("finished"), .ok)
        XCTAssertEqual(InboxStore.inkTone("failed"), .err)
    }

    func testAFinishedThreadReplays() async {
        let (api, _, _, _) = world()
        let thread = ThreadStore(api: api, liveInterval: .milliseconds(1))
        await thread.load("demo-checkout")
        XCTAssertTrue(thread.loaded)
        XCTAssertEqual(thread.turns.count, 1)
        XCTAssertEqual(thread.branch, "sidefleet/4e61fe7e")
        XCTAssertEqual(thread.machine, "hetzner-vps")
        XCTAssertEqual(thread.changes?.fileCount, 3)
        let doc = thread.changes?.files.first { $0.path == "docs/checkout.md" }
        XCTAssertNotNil(doc?.text, "edited markdown carries its whole new text")
        if let doc {
            let marks = MarkdownPreview.sections(doc.text ?? "", hunks: DiffParser.parse(doc.patch ?? "")).map(\.mark)
            XCTAssertEqual(marks, [.same, .del, .add, .same, .del, .add], "the demo's spec reads as the document with its edits marked")
        }
        XCTAssertFalse(thread.live)
        XCTAssertTrue(thread.hasSession)
        XCTAssertEqual(thread.context?.fill?.percent, 41)
        XCTAssertNotNil(thread.forkTurn)
        let groups = thread.turns[0].groups
        XCTAssertEqual(groups.filter { if case .text = $0 { true } else { false } }.count, 4)
        guard case .tools(_, let tools) = groups[1] else { return XCTFail() }
        XCTAssertEqual(ToolSummary.line(tools), "Ran a command")
        let hunks = DiffParser.parse(thread.changes?.files[0].patch ?? "")
        XCTAssertTrue(DiffParser.changes(hunks))
        XCTAssertEqual(hunks.flatMap(\.lines).filter { $0.kind == .add }.count, thread.changes?.files[0].additions, "the demo's patch agrees with its stats")
        XCTAssertEqual(hunks.flatMap(\.lines).filter { $0.kind == .del }.count, thread.changes?.files[0].deletions)
        let spec = DiffParser.parse(thread.changes?.files[1].patch ?? "").flatMap(\.lines)
        XCTAssertEqual(spec.filter { $0.kind == .add }.count, thread.changes?.files[1].additions)
        XCTAssertEqual(spec.filter { $0.kind == .del }.count, thread.changes?.files[1].deletions)
        thread.dispose()
    }

    func testApprovingCarriesTheTaskOn() async throws {
        let (api, fleet, _, _) = world()
        let thread = ThreadStore(api: api, liveInterval: .milliseconds(1))
        var ended = false
        thread.onRunEnded = { ended = true }
        await thread.load("demo-rate")
        await eventually("the approval arrives") { thread.turns.first?.activity == "Waiting for you to approve" }
        guard case .approval(let approval)? = thread.turns[0].items.last else { return XCTFail() }
        XCTAssertEqual(approval.main, "pnpm test src/routes/webhooks.test.ts")
        await fleet.refresh()
        XCTAssertEqual(fleet.waitingApprovals, 2, "this one and the policy hold")

        try await thread.decide(approval, approve: true)
        await eventually("it finishes") { thread.turns[0].run.status == .succeeded }
        guard case .approval(let done)? = thread.turns[0].items.first(where: { if case .approval = $0 { true } else { false } }) else { return XCTFail() }
        XCTAssertEqual(done.status, "approved")
        XCTAssertEqual(thread.changes?.fileCount, 1)
        await eventually("the list hears about it") { ended }
        await fleet.refresh()
        XCTAssertEqual(fleet.waitingApprovals, 1)
        thread.dispose()
    }

    /// A call one of the org's policies held: why, and "Always allow" adds a narrow policy and lets it run.
    func testAPolicyHoldExplainsItselfAndCanBeAllowedForGood() async throws {
        let (api, fleet, _, _) = world()
        let thread = ThreadStore(api: api, liveInterval: .milliseconds(1))
        await thread.load("demo-ledger")
        await eventually("the hold arrives") { thread.turns.first?.activity == "Waiting for you to approve" }
        let items = thread.turns[0].items
        guard case .policy(let blocked)? = items.first(where: { if case .policy = $0 { true } else { false } }) else { return XCTFail("the blocked push shows") }
        XCTAssertTrue(blocked.blocked)
        XCTAssertEqual(blocked.command, "git push origin main")
        XCTAssertEqual(blocked.headline, "Blocked by the Push to protected branches rule")
        XCTAssertEqual(blocked.advice, "Pushing to main isn't allowed; open a pull request instead.")
        guard case .approval(let hold)? = items.last else { return XCTFail() }
        XCTAssertTrue(hold.isPolicyHold)
        XCTAssertEqual(hold.policyName, "Production data access")
        XCTAssertEqual(hold.digest, "sha256:7f3a19c2e4b8d0a5c91e")
        XCTAssertNotNil(hold.guidance)

        let policy = try await thread.alwaysAllow(hold, scope: .repo)
        XCTAssertEqual(policy?.name, "Always allow in github.com/acme/storefront")
        await eventually("it runs and finishes") { thread.turns[0].run.status == .succeeded }
        guard case .approval(let done)? = thread.turns[0].items.first(where: { if case .approval = $0 { true } else { false } }) else { return XCTFail() }
        XCTAssertEqual(done.status, "approved")
        await fleet.refresh()
        XCTAssertEqual(fleet.waitingApprovals, 1, "the Ask me one is still waiting")
        thread.dispose()
    }

    /// The org's enforcement mode: read with the fleet, changed by an owner, and what watch mode saw.
    func testEnforcementMode() async throws {
        let (api, fleet, _, _) = world()
        await fleet.refresh()
        XCTAssertEqual(fleet.enforcement, .balanced)
        XCTAssertEqual(fleet.control?.chosen, true)
        XCTAssertEqual(fleet.enforcement.summary?.lead, "Balanced:")
        await fleet.setEnforcement(.watch)
        XCTAssertEqual(fleet.enforcement, .watch)
        XCTAssertEqual(fleet.control?.skipped.map(\.name), ["Shell in worktree"], "hand-edited policies are left alone and named")
        XCTAssertEqual(fleet.enforcement.summary?.rest, "nothing is blocked; Sidefleet notes what Balanced would stop.")
        let insight = try await api.controlInsight()
        XCTAssertEqual(insight.mode, .watch)
        XCTAssertEqual(insight.checked, 412)
        XCTAssertEqual(insight.items.first?.label, "Would be blocked")
        XCTAssertEqual(insight.items.first?.policy?.name, "Push to protected branches")
    }

    func testRunningATaskThenReplying() async throws {
        let (api, fleet, prefs, d) = world()
        await fleet.refresh()
        let model = NewTaskModel(fleet: fleet, prefs: prefs, defaults: d)
        model.syncSelection()
        XCTAssertFalse(model.canRun, "nothing typed yet")
        model.pick(repo: "github.com/acme/docs")
        model.task = "  Tidy the intro  "
        XCTAssertTrue(model.canRun)
        XCTAssertEqual(model.machines.map(\.id), ["mac-mini"], "only the online machine with the repo")
        XCTAssertEqual(model.body["task"]?.string, "Tidy the intro")
        XCTAssertTrue(model.explanation(now: Date()).isEmpty, "nothing unusual, so nothing to say")
        let sentence = { (inFull: Bool) in model.explanation(now: Date(), inFull: inFull).first?.map(\.text).joined() }
        XCTAssertEqual(sentence(true), "Runs with Claude Code on Mac mini with full access, on a new branch so your checkout stays untouched.", "before your first task")
        model.iso = "checkout"
        XCTAssertEqual(sentence(false), "Runs with Claude Code on Mac mini with full access, directly in the checkout.", "not on its own branch")
        model.iso = "worktree"
        XCTAssertNil(model.memoryFull)
        XCTAssertNil(model.diskFull)

        // Only the VPS has Antigravity, and it's short of memory.
        model.pick(repo: "github.com/acme/storefront")
        model.pick(agent: .antigravity)
        XCTAssertEqual(model.memoryFull, "Memory nearly full: 14.9 / 16 GB")
        model.pick(agent: .claude)
        model.pick(repo: "github.com/acme/docs")

        let id = await model.run()
        XCTAssertNotNil(id)
        XCTAssertEqual(model.task, "", "the box empties")

        let thread = ThreadStore(api: api, liveInterval: .milliseconds(1))
        await thread.load(id!)
        await eventually("the first message finishes") { thread.turns[0].run.status == .succeeded }
        XCTAssertTrue(thread.hasSession)

        let reply = ReplyModel(thread: thread, toasts: fleet.toasts)
        reply.syncFromThread()
        XCTAssertTrue(reply.hint.hasPrefix("Continues the same session on mac-mini"), reply.hint)
        reply.text = "One more thing"
        await reply.send()
        XCTAssertEqual(thread.turns.count, 2)
        XCTAssertEqual(reply.text, "")
        await eventually("the reply finishes") { thread.turns[1].run.status == .succeeded }
        thread.dispose()
    }

    func testQueuedMessagesWaitAndStopDropsThem() async throws {
        let (api, _, _, _) = world()
        let thread = ThreadStore(api: api, liveInterval: .milliseconds(1))
        await thread.load("demo-guide")
        XCTAssertTrue(thread.live)
        let reply = ReplyModel(thread: thread, toasts: ToastCenter())
        reply.syncFromThread()
        XCTAssertEqual(reply.placeholder, "Queue your next message…")
        reply.text = "Then this"
        await reply.send()
        XCTAssertEqual(thread.turns.count, 2)
        XCTAssertTrue(thread.isWaiting(thread.turns[1].run.id))
        XCTAssertEqual(thread.queuedCount, 1)

        try await thread.stop()
        await eventually("both stop") { thread.turns.allSatisfy { $0.run.status == .stopped } }
        XCTAssertEqual(thread.queuedCount, 0)
        thread.dispose()
    }

    func testSwitchingAgentInAReply() async throws {
        let (api, _, _, _) = world()
        let thread = ThreadStore(api: api)
        await thread.load("demo-tax")
        let reply = ReplyModel(thread: thread, toasts: ToastCenter())
        reply.syncFromThread()
        XCTAssertEqual(reply.agent, .claude)
        XCTAssertEqual(reply.model, "haiku")
        reply.pick(agent: .codex)
        XCTAssertTrue(reply.switching)
        XCTAssertEqual(reply.placeholder, "Message Codex…")
        XCTAssertEqual(reply.model, "", "its default, as this thread never used it")
        reply.perm = "ask"
        XCTAssertEqual(reply.replyPerm, "acceptEdits", "only Claude Code can ask")
        thread.dispose()
    }

    func testAComposerFollowsTheMachines() async {
        let (_, fleet, prefs, d) = world()
        d.set("codex", forKey: "sidefleet_agent")
        await fleet.refresh()
        let model = NewTaskModel(fleet: fleet, prefs: prefs, defaults: d)
        model.syncSelection()
        model.pick(repo: "github.com/acme/storefront")
        // The Mac mini has Codex and the VPS doesn't.
        XCTAssertEqual(model.machines.map(\.id), ["mac-mini"])
        XCTAssertEqual(model.models.first, "gpt-6-luna")
        XCTAssertEqual(model.effectivePerm, "bypassPermissions")
        model.perm = "ask"
        XCTAssertEqual(model.effectivePerm, "acceptEdits", "only Claude Code can ask")
        XCTAssertNotNil(model.body["permission_mode"])
        model.pick(agent: .opencode)
        XCTAssertEqual(model.machines.map(\.id), ["hetzner-vps"])
        XCTAssertEqual(model.unavailable(.opencode), nil)
        // Antigravity is on the VPS too, with the models its Google sign-in offers.
        model.pick(agent: .antigravity)
        XCTAssertEqual(model.machines.map(\.id), ["hetzner-vps"])
        XCTAssertEqual(model.models.first, "gemini-4-neon-high")
        XCTAssertEqual(model.model, "", "the machine's default until one is picked")
        XCTAssertNil(model.warning)
        model.pick(model: "gemini-4-neon-high")
        XCTAssertTrue(model.modelOK)
        XCTAssertEqual(model.body["agent"]?.string, "antigravity")
        XCTAssertEqual(model.body["model"]?.string, "gemini-4-neon-high")
        model.pick(model: "bad model")
        XCTAssertFalse(model.modelOK)
    }

    func testForkModelExplains() async throws {
        let (api, fleet, prefs, _) = world()
        await fleet.refresh()
        let runs = try await api.thread("demo-checkout")
        let fork = ForkModel(run: runs[0], hasFiles: true, fleet: fleet, prefs: prefs)
        XCTAssertEqual(fork.filesOn, "hetzner-vps")
        XCTAssertTrue(fork.withFiles)
        XCTAssertTrue(fork.explanation.contains("with the files as they were after it"))
        XCTAssertFalse(fork.can)
        fork.task = "Try it another way"
        XCTAssertTrue(fork.can)
        let id = await fork.submit()
        XCTAssertNotNil(id)
    }

    func testArchiveAndUndo() async {
        let (_, fleet, _, _) = world()
        await fleet.refresh()
        let r = fleet.runs.first { $0.id == "demo-tax" }!
        await fleet.setArchived(r, archived: true)
        XCTAssertFalse(fleet.runs.contains { $0.id == "demo-tax" })
        XCTAssertEqual(fleet.toasts.toasts.last?.title, "Archived")
        await fleet.setArchived(r, archived: false)
        XCTAssertTrue(fleet.runs.contains { $0.id == "demo-tax" })
    }

    func testPinMovesAThreadToTheTopAndBack() async {
        let (_, fleet, _, _) = world()
        await fleet.refresh()
        let r = fleet.runs.first { $0.id == "demo-tax" }!
        await fleet.setPinned(r, pinned: true)
        let pinnedAt = fleet.runs.first { $0.id == "demo-tax" }?.run.pinnedAt
        XCTAssertNotNil(pinnedAt, "the demo backend kept it")
        var s = SidebarSections(runs: fleet.runs, userID: nil, teamScope: true, filtering: false, now: Date())
        XCTAssertEqual(s.pinned.map(\.id), ["demo-images", "demo-tax"], "in the order they were pinned")
        await fleet.setPinned(fleet.runs.first { $0.id == "demo-tax" }!, pinned: true)
        XCTAssertEqual(fleet.runs.first { $0.id == "demo-tax" }?.run.pinnedAt, pinnedAt, "pinning again keeps the first time")
        await fleet.setPinned(r, pinned: false)
        XCTAssertNil(fleet.runs.first { $0.id == "demo-tax" }?.run.pinnedAt)
        s = SidebarSections(runs: fleet.runs, userID: nil, teamScope: true, filtering: false, now: Date())
        XCTAssertEqual(s.pinned.map(\.id), ["demo-images"])
    }

    func testSnoozeHidesThenWakes() async {
        let (_, fleet, _, _) = world()
        await fleet.refresh()
        let r = fleet.runs.first { $0.id == "demo-tax" }!
        await fleet.setSnoozed(r, until: Date().addingTimeInterval(3600))
        XCTAssertTrue(fleet.runs.first { $0.id == "demo-tax" }!.isSnoozed(now: Date()))
        await fleet.setSnoozed(r, until: nil)
        XCTAssertFalse(fleet.runs.first { $0.id == "demo-tax" }!.isSnoozed(now: Date()))
    }

    func testInboxFollowsAndDismisses() async {
        let api = API(backend: DemoBackend(speed: 50))
        let inbox = InboxStore(api: api)
        inbox.connect()
        await eventually("it loads") { inbox.loaded }
        // Tasks holding a command for approval come first.
        XCTAssertEqual(Set(inbox.items.prefix(2).map(\.id)), ["demo-rate", "demo-ledger"])
        XCTAssertTrue(inbox.items.prefix(2).allSatisfy(\.isHeld))
        XCTAssertEqual(inbox.items.filter { !$0.isHeld }.map(\.id), ["demo-checkout", "demo-stripe", "demo-signin"])
        XCTAssertEqual(inbox.item(for: "demo-stripe")?.reason, "failed")
        XCTAssertEqual(inbox.item(for: "demo-signin")?.reason, "signed_out")
        XCTAssertEqual(inbox.item(for: "demo-signin")?.signIn?.machine, "Hetzner VPS")
        await inbox.dismiss("demo-checkout")
        XCTAssertEqual(inbox.items.filter { !$0.isHeld }.map(\.id), ["demo-stripe", "demo-signin"])
        await inbox.dismiss("demo-rate")
        XCTAssertNotNil(inbox.item(for: "demo-rate"), "a held command waits until someone answers it")
        await inbox.clearAll()
        // A frame from before can still be on its way; the stream settles on the truth.
        await eventually("only the held ones are left") { inbox.items.map(\.id).sorted() == ["demo-ledger", "demo-rate"] }
        inbox.disconnect()
    }

    func testAHeldCommandIsInTheInboxUntilItIsAnswered() async throws {
        let api = API(backend: DemoBackend(speed: 50))
        let inbox = InboxStore(api: api)
        inbox.connect()
        await eventually("it loads") { inbox.loaded }
        let before = inbox.items.count
        XCTAssertEqual(inbox.item(for: "demo-rate")?.reason, "approval_needed")
        let thread = ThreadStore(api: api, liveInterval: .milliseconds(1), retryAfter: .milliseconds(50))
        await thread.load("demo-rate")
        await eventually("the hold arrives") { thread.held == 1 }
        let pending = thread.turns.flatMap(\.items).compactMap { if case .approval(let a) = $0, a.status == "pending" { a } else { nil } }.first
        try await thread.decide(try XCTUnwrap(pending), approve: true)
        await eventually("answered: out of the inbox") { inbox.item(for: "demo-rate") == nil }
        XCTAssertEqual(inbox.items.count, before - 1)
        inbox.disconnect()
    }

    func testAQueuedTaskSaysWhichTaskHoldsTheSlot() throws {
        func summary(_ blocked: JSONValue) throws -> RunSummary {
            try JSONDecoder().decode(RunSummary.self, from: JSONEncoder().encode([
                "id": "t2", "task": "List the files", "repo": "github.com/qa/demo-app", "status": "queued", "agent": "claude", "model": "",
                "created_at": "2026-11-30T12:00:00Z", "thread_status": "queued", "blocked": blocked,
            ] as JSONValue))
        }
        let s = try summary(["reason": "busy", "machine": "studio", "worker_id": "studio", "busy": 1, "slots": 1, "machines": 1,
                             "holders": [["task_id": "t1", "title": "Check the database version", "waiting_on_you": true]]])
        XCTAssertNil(s.blocked, "busy isn't a suspension")
        let b = try XCTUnwrap(s.busy)
        XCTAssertEqual(b.short, "Waiting for a free slot on studio")
        XCTAssertEqual(b.note, "Waiting for a free slot on studio: 1 of 1 busy (a task waiting for your approval).")
        XCTAssertEqual(b.holders.first?.taskID, "t1")
        var two = b
        two.slots = 2
        two.busy = 2
        two.holders.append(.init(taskID: "t3", title: "Update the docs", waitingOnYou: false))
        XCTAssertEqual(two.note, "Waiting for a free slot on studio: 2 of 2 busy (1 running task and 1 waiting for your approval).")
        let suspended = try summary(["reason": "agent_suspended", "agent": "codex", "machine": "studio", "worker_id": "studio", "agent_id": "ag-1"])
        XCTAssertNil(suspended.busy)
        XCTAssertEqual(suspended.blocked?.agent, .codex)
    }

    func testAnExpiredApprovalReadsAsSuch() throws {
        let item = try JSONDecoder().decode(InboxItem.self, from: JSONEncoder().encode([
            "id": "t1", "title": "Check the database version", "reason": "approval_expired", "label": "Approval expired: it went on without it",
            "detail": "Bash: psql --version", "since": "2026-11-30T12:00:00Z",
        ] as JSONValue))
        XCTAssertFalse(item.isHeld, "nothing waits any more: viewing it clears it")
        XCTAssertEqual(InboxStore.tone(item.reason), .queue)
        XCTAssertEqual(InboxStore.tone("signed_out"), .queue, "as on the web")
    }

    func testNotificationsOnlyForWhatsNew() async throws {
        func item(_ id: String, since: String) throws -> InboxItem {
            try JSONDecoder().decode(InboxItem.self, from: JSONEncoder().encode(["id": .string(id), "title": "Line one\nline two", "label": "Failed", "since": .string(since), "reason": "failed"] as JSONValue))
        }
        var planner = NotificationPlanner()
        let a = try item("a", since: "2026-11-07T07:00:00Z")
        XCTAssertEqual(planner.inboxChanged([a], visible: nil), [], "launching doesn't set off a burst")
        let b = try item("b", since: "2026-11-07T07:01:00Z")
        XCTAssertEqual(planner.inboxChanged([b, a], visible: nil), [.init(threadID: "b", title: "Line one", body: "Failed")], "only the title's first line, never output")
        let c = try item("c", since: "2026-11-07T07:02:00Z")
        XCTAssertEqual(planner.inboxChanged([c, b, a], visible: "c"), [], "not while you're looking at it")
        let again = try item("a", since: "2026-11-07T07:05:00Z")
        XCTAssertEqual(planner.inboxChanged([again, c, b], visible: nil).map(\.threadID), ["a"], "waiting again counts")
    }

    func testPrefsPersistAndOnlySyncedOnesGoUp() async {
        let d = defaults()
        let prefs = PrefsStore(defaults: d)
        XCTAssertEqual(prefs.sendKeys(.task), "⌘↵")
        XCTAssertEqual(prefs.sendKeys(.reply), "↵")
        prefs.set(\.sendKey, .modEnter)
        prefs.set(\.diffView, .split)
        prefs.set(\.diffHtml, .code)
        prefs.set(\.permission, "ask")
        XCTAssertEqual(prefs.sendKeys(.reply), "⌘↵")
        XCTAssertEqual(prefs.permission(for: .codex), "acceptEdits")
        let again = PrefsStore(defaults: d)
        XCTAssertEqual(again.sendKey, .modEnter)
        XCTAssertEqual(again.diffView, .split)
        XCTAssertEqual(again.diffHtml, .code)
        XCTAssertEqual(again.permission, "ask")
    }

    func testSeenMarksRead() async throws {
        let d = defaults()
        let (_, fleet, _, _) = world()
        await fleet.refresh()
        let seen = SeenStore(defaults: d)
        seen.start(fleet.runs)
        let r = fleet.runs.first { $0.id == "demo-tax" }!
        XCTAssertFalse(seen.isUnread(r), "the first launch marks everything seen")
        var later = r
        later.lastActivityAt = Date().addingTimeInterval(1000)
        XCTAssertTrue(seen.isUnread(later))
        seen.mark(later)
        XCTAssertFalse(seen.isUnread(later))
        XCTAssertFalse(SeenStore(defaults: d).isUnread(later), "it sticks")
    }

    func testCanRetryLatestFailedTurn() throws {
        func run(_ id: String, status: String, sessionID: String? = nil, kind: String = "agent", task: String = "try this") throws -> Run {
            var obj: [String: JSONValue] = [
                "id": .string(id), "task": .string(task), "agent": "claude", "model": "opus",
                "repo": "acme/api", "status": .string(status), "kind": .string(kind),
            ]
            if let s = sessionID { obj["session_id"] = .string(s) }
            return try JSONDecoder().decode(Run.self, from: JSONEncoder().encode(JSONValue.object(obj)))
        }
        let (api, _, _, _) = world()
        let thread = ThreadStore(api: api)
        let first = Turn(run: try run("r1", status: "succeeded", sessionID: "sess-1"))
        let failed = Turn(run: try run("r2", status: "failed"))
        thread.turns = [first, failed]
        XCTAssertFalse(thread.canRetry(first), "only the latest failed turn can be retried")
        XCTAssertTrue(thread.canRetry(failed))

        let noSession = ThreadStore(api: api)
        let soloFailed = Turn(run: try run("r3", status: "failed"))
        noSession.turns = [soloFailed]
        XCTAssertTrue(noSession.canRetry(soloFailed), "without a session it starts a new one")
    }

    /// The agent was signed out (or its machine restarted) before it got going: the thread still takes replies.
    func testAThreadWithoutASessionCanStillBeAnswered() async throws {
        let (api, _, _, _) = world()
        let thread = ThreadStore(api: api, liveInterval: .milliseconds(1))
        await thread.load("demo-restart")
        XCTAssertTrue(thread.fresh)
        let reply = ReplyModel(thread: thread, toasts: ToastCenter())
        reply.syncFromThread()
        XCTAssertTrue(reply.canReply)
        XCTAssertEqual(reply.hint, "Starts a new session with the conversation so far.")
        try await thread.reply("try again", permission: nil)
        XCTAssertEqual(thread.turns.count, 2)
        thread.dispose()
    }

    /// Replaying a multi-turn finished thread never flips status back to running or queued.
    func testFinishedThreadLoadsWithoutStatusFlicker() async throws {
        let (api, _, _, _) = world()
        let thread = ThreadStore(api: api)
        await thread.load("demo-json")
        XCTAssertTrue(thread.loaded)
        XCTAssertEqual(thread.turns.count, 2)
        XCTAssertFalse(thread.live)
        XCTAssertEqual(thread.current?.status, .succeeded)
        XCTAssertTrue(thread.turns.allSatisfy { $0.run.status == .succeeded && $0.activity == nil })
        XCTAssertFalse(thread.turns[0].items.isEmpty)
        XCTAssertFalse(thread.turns[1].items.isEmpty)

        // Even if a historical queued/running status event hits a finished turn, its status stays terminal.
        var finished = thread.turns[0]
        let now = Date()
        finished.apply(RunEvent(runID: finished.run.id, seq: 99, kind: "status", payload: ["status": "queued"], at: now))
        XCTAssertEqual(finished.run.status, .succeeded)
        finished.apply(RunEvent(runID: finished.run.id, seq: 100, kind: "status", payload: ["status": "running", "worker_id": "mac-mini"], at: now))
        XCTAssertEqual(finished.run.status, .succeeded)
        XCTAssertNil(finished.activity)
    }

    func testDismissedPRStorePersistsAndCaps() {
        let d = defaults()
        let store = DismissedPRStore(defaults: d, maxCount: 3)
        XCTAssertFalse(store.isDismissed("r1"))

        store.dismiss("r1")
        store.dismiss("r2")
        store.dismiss("r3")
        XCTAssertTrue(store.isDismissed("r1"))
        XCTAssertTrue(DismissedPRStore(defaults: d, maxCount: 3).isDismissed("r1"), "it sticks")

        // Re-dismissing r1 refreshes its recency, so adding r4 evicts r2 instead of r1.
        store.dismiss("r1")
        store.dismiss("r4")
        XCTAssertTrue(store.isDismissed("r1"))
        XCTAssertFalse(store.isDismissed("r2"))
        XCTAssertTrue(store.isDismissed("r3"))
        XCTAssertTrue(store.isDismissed("r4"))

        store.restore("r3")
        XCTAssertFalse(store.isDismissed("r3"))
        XCTAssertFalse(DismissedPRStore(defaults: d, maxCount: 3).isDismissed("r3"))
    }
}
