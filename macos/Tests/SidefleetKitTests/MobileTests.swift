import Foundation
import XCTest
@testable import SidefleetKit

/// What the phone app adds to the kit: a first screen from disk, streams that pick up after the app was
/// suspended, held commands answered from the list, and drafts that outlive the app.
@MainActor
final class MobileTests: XCTestCase {
    private func defaults() -> UserDefaults {
        let name = "sf-mobile-\(UUID().uuidString)"
        let d = UserDefaults(suiteName: name)!
        d.removePersistentDomain(forName: name)
        return d
    }

    private func folder() -> URL { FileManager.default.temporaryDirectory.appendingPathComponent("sf-snap-\(UUID().uuidString)") }

    private func eventually(_ what: String, timeout: TimeInterval = 10, _ check: () -> Bool) async {
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            if check() { return }
            try? await Task.sleep(for: .milliseconds(20))
        }
        XCTFail("never happened: \(what)")
    }

    // MARK: The first screen from disk

    func testTheListShowsFromDiskBeforeTheNetworkAnswers() async throws {
        let dir = folder()
        defer { try? FileManager.default.removeItem(at: dir) }
        let first = SnapshotBackend(DemoBackend(speed: 50), folder: dir)
        let fleet = FleetStore(api: API(backend: first), toasts: ToastCenter(), defaults: defaults())
        fleet.prime(from: first)
        XCTAssertFalse(fleet.loaded, "nothing kept yet")
        await fleet.refresh()
        XCTAssertGreaterThan(fleet.runs.count, 5)

        // The next launch, with no network at all.
        let next = SnapshotBackend(OfflineBackend(), folder: dir)
        let again = FleetStore(api: API(backend: next), toasts: ToastCenter(), defaults: defaults())
        again.prime(from: next)
        XCTAssertTrue(again.loaded)
        XCTAssertEqual(again.conn, .connecting, "it says the list may be old")
        XCTAssertEqual(again.runs.map(\.id), fleet.runs.map(\.id))
        XCTAssertEqual(again.me?.user?.login, "ada")
        XCTAssertEqual(again.members, fleet.members)
        XCTAssertTrue(again.multi, "teammates' tasks are still told from yours")
        await again.refresh()
        XCTAssertEqual(again.conn, .unreachable)
        XCTAssertFalse(again.runs.isEmpty, "the list stays when the network doesn't")

        // Another org has its own copy, and signing out leaves none.
        next.setOrg("other")
        XCTAssertNil(next.saved(SnapshotBackend.runs, as: [RunSummary].self))
        next.setOrg("")
        XCTAssertNotNil(next.saved(SnapshotBackend.runs, as: [RunSummary].self))
        next.clear()
        XCTAssertNil(next.saved(SnapshotBackend.runs, as: [RunSummary].self))
    }

    // MARK: Streams after the app was suspended

    func testAThreadPicksUpWhereItsStreamWasCut() async throws {
        let backend = CutBackend()
        let thread = ThreadStore(api: API(backend: backend), liveInterval: .milliseconds(5), retryAfter: .seconds(60))
        await thread.load("r1")
        await eventually("the first event") { thread.turns.first?.items.count == 1 }

        // Suspended: the stream is dead but nobody said so. Back in front, it is asked for again
        // from the last event shown, and an event already shown doesn't show twice.
        thread.reconnect()
        await eventually("the rest") { thread.turns.first?.run.status == .succeeded }
        XCTAssertEqual(backend.asked, [0, 1], "from what the history held, then from the last event shown")
        let texts = thread.turns[0].items.compactMap { if case .text(_, let t, _) = $0 { t } else { nil } }
        XCTAssertEqual(texts, ["one", "two"])
        thread.dispose()
    }

    func testAThreadLoadedAgainShowsWhatWasSaidElsewhere() async throws {
        let api = API(backend: DemoBackend(speed: 50))
        let thread = ThreadStore(api: api, retryAfter: .milliseconds(50))
        await thread.load("demo-checkout")
        let before = thread.turns.count
        // A reply from another device: the list's count says so, and loading again brings it in once.
        _ = try await api.sendMessage(root: "demo-checkout", body: ["task": "And the docs?"])
        thread.pause()
        await thread.load("demo-checkout")
        XCTAssertEqual(thread.turns.count, before + 1)
        await eventually("the new turn finishes") { !thread.live }
        let ids = thread.turns.flatMap { $0.items.map(\.id) }
        XCTAssertEqual(ids.count, Set(ids).count, "no event shows twice")
        thread.dispose()

        let gone = ThreadStore(api: api)
        await gone.load("nope")
        XCTAssertTrue(gone.missing)
        let offline = ThreadStore(api: API(backend: OfflineBackend()))
        await offline.load("demo-checkout")
        XCTAssertFalse(offline.missing, "out of reach isn't the same as gone")
        XCTAssertNotNil(offline.error)
    }

    func testTheInboxKeepsItsItemsWhileItReconnects() async throws {
        let inbox = InboxStore(api: API(backend: DemoBackend(speed: 50)))
        inbox.connect()
        await eventually("the inbox") { inbox.loaded }
        let before = inbox.items
        XCTAssertFalse(before.isEmpty)
        inbox.reconnect()
        XCTAssertEqual(inbox.items, before)
        inbox.connect()
        XCTAssertTrue(inbox.items.isEmpty, "another org starts empty")
        inbox.disconnect()
    }

    // MARK: Held commands

    func testHeldCommandsAreAnsweredFromTheList() async throws {
        let api = API(backend: DemoBackend(speed: 50))
        let fleet = FleetStore(api: api, toasts: ToastCenter(), defaults: defaults())
        let held = HeldStore(fleet: fleet)
        await held.refresh()
        XCTAssertTrue(held.items.isEmpty, "nothing is asked for before the fleet says something waits")
        await fleet.refresh()
        await held.refresh()
        XCTAssertEqual(held.items.map(\.id), ["ap-2", "ap-1", "ap-5"], "the ones that run out first come first")
        XCTAssertEqual(held.taskIDs, ["demo-ledger", "demo-rate"])

        let ask = try XCTUnwrap(held.items.first { $0.id == "ap-5" })
        XCTAssertEqual(ask.choices(isOwner: true), [.approve, .deny], "Ask me has no rule to add")
        let ok = await held.choose(ask, .approve)
        XCTAssertTrue(ok)
        XCTAssertFalse(held.items.contains { $0.id == "ap-5" })
        // The task's own thread knows.
        let events = try await api.threadEvents("demo-rate")
        XCTAssertEqual(events.last { $0.kind == "approval_decided" }?.payload["status"]?.string, "approved")

        // Answered in the thread: the list drops it on the next look.
        _ = try await api.decide(run: "demo-ledger", approval: "approval-ledger", approve: false)
        await fleet.refresh()
        await held.refresh()
        XCTAssertEqual(held.items.map(\.id), ["ap-2"])

        // Too late: it goes, and a toast says why.
        let stale = try XCTUnwrap(held.items.first)
        _ = try await api.decideControlApproval(stale.id, approve: false)
        let late = await held.choose(stale, .approve)
        XCTAssertFalse(late)
        XCTAssertTrue(held.items.isEmpty)
        XCTAssertEqual(fleet.toasts.toasts.last?.title, "Could not approve")
    }

    func testOnlyWhatIsShownInFullCanBeApprovedFromTheList() throws {
        func ask(_ tool: String, _ command: String) throws -> ControlApproval {
            let json: JSONValue = ["id": "a", "status": "pending", "tool_name": .string(tool), "command": .string(command)]
            return try JSONDecoder().decode(ControlApproval.self, from: JSONEncoder().encode(json))
        }
        XCTAssertTrue(try ask("Bash", String(repeating: "x", count: 900)).shownInFull, "a shell command is never cut")
        XCTAssertFalse(try ask("Edit", "src/auth.ts").shownInFull, "the path says nothing about the edit")
        XCTAssertTrue(try ask("mcp__github__get_issue", #"{"number":4}"#).shownInFull)
        XCTAssertFalse(try ask("mcp__github__create_file", String(repeating: "x", count: 240)).shownInFull, "cut by the server")
    }

    // MARK: Signing an agent in, from its page and back

    func testASignInSurvivesTheTripToTheBrowser() async throws {
        let flaky = FlakyBackend(DemoBackend(speed: 50))
        let model = SignInModel(target: SignInTarget(workerID: "hetzner-vps", machine: "Hetzner VPS", agent: .claude), api: API(backend: flaky), pollEvery: .milliseconds(20)) { _ in }
        model.start()
        await eventually("the code prompt") { model.state == "needs_code" }
        flaky.down = true
        try await Task.sleep(for: .milliseconds(120))
        XCTAssertEqual(model.state, "needs_code", "a few lost polls aren't the end of it")
        flaky.down = false
        model.code = "abc"
        await model.send()
        await eventually("signed in") { model.state == "done" }
    }

    // MARK: What was typed

    func testDraftsOutliveTheApp() {
        let d = defaults()
        let drafts = DraftStore(defaults: d)
        drafts["t1"] = "Also run the"
        drafts[DraftStore.newTask] = "Fix the"
        drafts["t2"] = "  \n"
        let later = DraftStore(defaults: d)
        XCTAssertEqual(later["t1"], "Also run the")
        XCTAssertEqual(later[DraftStore.newTask], "Fix the")
        XCTAssertEqual(later["t2"], "")
        later["t1"] = ""
        XCTAssertEqual(DraftStore(defaults: d)["t1"], "")
        for i in 0..<80 { later["many-\(i)"] = "x" }
        XCTAssertEqual(later["many-79"], "x")
        XCTAssertEqual(later[DraftStore.newTask], "Fix the", "the new task's is never the one dropped")
        later.clear()
        XCTAssertEqual(DraftStore(defaults: d)["many-79"], "")
    }

    // MARK: Notifications from the background

    func testThePlannerPicksUpFromWhatItKnewWhenTheAppWasOpen() async throws {
        let api = API(backend: DemoBackend(speed: 50))
        let items = try await api.inbox()
        XCTAssertGreaterThan(items.count, 2)
        var planner = NotificationPlanner()
        XCTAssertEqual(planner.inboxChanged(Array(items.dropFirst()), visible: nil), [], "the first look only remembers")
        var woken = try JSONDecoder().decode(NotificationPlanner.self, from: JSONEncoder().encode(planner))
        XCTAssertEqual(woken, planner)
        XCTAssertEqual(woken.inboxChanged(items, visible: nil).map(\.threadID), [items[0].id])
    }
}

/// Loses its connection on asking.
private final class FlakyBackend: Backend, @unchecked Sendable {
    private let inner: Backend
    private let lock = NSLock()
    private var isDown = false
    var down: Bool {
        get { lock.withLock { isDown } }
        set { lock.withLock { isDown = newValue } }
    }

    init(_ inner: Backend) { self.inner = inner }
    func setOrg(_ id: String) { inner.setOrg(id) }
    func send(_ method: String, _ path: String, body: JSONValue?) async throws -> Data {
        if down { throw APIError.transport("The network connection was lost.") }
        return try await inner.send(method, path, body: body)
    }
    func stream(_ path: String, lastEventID: Int?) -> AsyncThrowingStream<SSEFrame, Error> { inner.stream(path, lastEventID: lastEventID) }
}

private struct OfflineBackend: Backend {
    func send(_ method: String, _ path: String, body: JSONValue?) async throws -> Data { throw APIError.transport("offline") }
    func stream(_ path: String, lastEventID: Int?) -> AsyncThrowingStream<SSEFrame, Error> { AsyncThrowingStream { $0.finish(throwing: APIError.transport("offline")) } }
    func setOrg(_ id: String) {}
}

/// One running task whose first stream goes quiet after an event, as a suspended phone's does.
private final class CutBackend: Backend, @unchecked Sendable {
    private let lock = NSLock()
    private var from: [Int] = []
    var asked: [Int] { lock.withLock { from } }

    func setOrg(_ id: String) {}

    func send(_ method: String, _ path: String, body: JSONValue?) async throws -> Data {
        if path.hasSuffix("/thread/events") {
            return Data(#"[{"run_id":"r1","seq":0,"kind":"status","payload":{"status":"running","worker_id":"box"},"at":"2026-11-07T07:00:00Z"}]"#.utf8)
        }
        return Data(#"[{"id":"r1","task":"Do it","status":"running","worker_id":"box","created_at":"2026-11-07T07:00:00Z"}]"#.utf8)
    }

    func stream(_ path: String, lastEventID: Int?) -> AsyncThrowingStream<SSEFrame, Error> {
        let n = lock.withLock {
            from.append(lastEventID ?? -1)
            return from.count
        }
        func text(_ seq: Int, _ s: String) -> SSEFrame {
            SSEFrame(event: "assistant_text", data: #"{"run_id":"r1","seq":\#(seq),"kind":"assistant_text","payload":{"text":"\#(s)"},"at":"2026-11-07T07:00:0\#(seq)Z"}"#, id: "\(seq)")
        }
        return AsyncThrowingStream { c in
            c.yield(text(1, "one"))
            guard n > 1 else { return }
            c.yield(text(2, "two"))
            c.yield(SSEFrame(event: "status", data: #"{"run_id":"r1","seq":3,"kind":"status","payload":{"status":"succeeded"},"at":"2026-11-07T07:00:03Z"}"#, id: "3"))
            c.yield(SSEFrame(event: "end", data: "", id: nil))
            c.finish()
        }
    }
}
