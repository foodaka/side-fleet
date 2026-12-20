import Foundation
import XCTest
@testable import SidefleetKit

/// Renaming a thread, and having its agent name it again: the same rules as the control plane and the page.
@MainActor
final class ThreadTitleTests: XCTestCase {
    private func fleet(_ backend: Backend) -> FleetStore {
        let name = "sf-test-\(UUID().uuidString)"
        let d = UserDefaults(suiteName: name)!
        d.removePersistentDomain(forName: name)
        let f = FleetStore(api: API(backend: backend), toasts: ToastCenter(), defaults: d)
        f.titlePoll = .milliseconds(10)
        return f
    }

    func testTypedTitlesAreOneLineAndNotTooLong() {
        XCTAssertEqual(ThreadTitle.typed("  Fix   the\nlogin loop "), "Fix the login loop")
        XCTAssertEqual(ThreadTitle.typed("\"Quoted.\""), "\"Quoted.\"", "what someone typed stays as typed")
        XCTAssertNil(ThreadTitle.typed(" \n "))
        XCTAssertNotNil(ThreadTitle.typed(String(repeating: "é", count: 80)))
        XCTAssertNil(ThreadTitle.typed(String(repeating: "é", count: 81)))
        XCTAssertEqual(ThreadRename(id: "r", title: String(repeating: "a", count: 90)).title.count, 80, "the field starts cut to what's kept")
    }

    func testOnlyClaudeCodeAndCodexWriteTitles() {
        XCTAssertTrue(ThreadTitle.writes(agent: .claude, latest: nil))
        XCTAssertTrue(ThreadTitle.writes(agent: .opencode, latest: .codex))
        XCTAssertTrue(ThreadTitle.writes(agent: .codex, latest: .opencode))
        XCTAssertFalse(ThreadTitle.writes(agent: .opencode, latest: .opencode), "may be a local model")
        XCTAssertFalse(ThreadTitle.writes(agent: .antigravity, latest: nil))
    }

    func testRenamingShowsTheTitleEverywhereAtOnce() async throws {
        let fleet = fleet(DemoBackend(speed: 50))
        await fleet.refresh()
        try await fleet.renameThread("demo-tax", title: "  Shipping   tax lookup ")
        XCTAssertEqual(fleet.runs.first { $0.id == "demo-tax" }?.run.topic, "Shipping tax lookup")
        XCTAssertEqual(fleet.titles["demo-tax"], "Shipping tax lookup")
        let root = try await fleet.api.thread("demo-tax")[0]
        XCTAssertEqual(fleet.topic(root), "Shipping tax lookup")
        await fleet.refresh()
        XCTAssertEqual(fleet.runs.first { $0.id == "demo-tax" }?.run.topic, "Shipping tax lookup", "the demo backend kept it")
        do {
            try await fleet.renameThread("demo-tax", title: " ")
            XCTFail("an empty title is refused")
        } catch {
            XCTAssertEqual((error as? APIError)?.httpStatus, 400)
        }
    }

    func testRegeneratingWaitsForTheMachineThenShowsTheNewTitle() async {
        let fleet = fleet(DemoBackend(speed: 50))
        await fleet.refresh()
        let before = fleet.runs.first { $0.id == "demo-checkout" }?.run.topic
        let going = Task { await fleet.regenerateTitle("demo-checkout") }
        await Task.yield()
        XCTAssertTrue(fleet.retitling.contains("demo-checkout"), "the row shows it's being written")
        await going.value
        XCTAssertFalse(fleet.retitling.contains("demo-checkout"))
        let after = fleet.runs.first { $0.id == "demo-checkout" }?.run.topic
        XCTAssertEqual(after, "Stop the checkout test racing the cart")
        XCTAssertNotEqual(after, before)
        XCTAssertTrue(fleet.toasts.toasts.isEmpty)
    }

    func testAFailedJobSaysWhyAndKeepsTheTitle() async {
        let backend = TitleBackend(answers: [.job(state: "waiting"), .job(state: "failed", message: "Claude Code couldn't name it: not signed in")])
        let fleet = fleet(backend)
        await fleet.regenerateTitle("root")
        XCTAssertTrue(fleet.titles.isEmpty)
        XCTAssertEqual(fleet.toasts.toasts.first?.title, "Could not write a new title")
        XCTAssertEqual(fleet.toasts.toasts.first?.detail, "Claude Code couldn't name it: not signed in")
        XCTAssertTrue(fleet.retitling.isEmpty)
    }

    func testAForgottenJobSaysTheControlPlaneRestarted() async {
        let fleet = fleet(TitleBackend(answers: [.job(state: "working"), .error(404, "no title is being written for this thread")]))
        await fleet.regenerateTitle("root")
        XCTAssertEqual(fleet.toasts.toasts.first?.detail, "The control plane restarted; try again.")
    }

    func testARefusalShowsTheControlPlanesReason() async {
        let fleet = fleet(TitleBackend(answers: [.error(409, "studio is offline; try again when it's back, or rename the thread")]))
        await fleet.regenerateTitle("root")
        XCTAssertEqual(fleet.toasts.toasts.first?.detail, "studio is offline; try again when it's back, or rename the thread")
    }

    func testItGivesUpOnAMachineThatNeverAnswers() async {
        let fleet = fleet(TitleBackend(answers: [.job(state: "waiting")], repeatLast: true))
        fleet.titleTimeout = 0.05
        await fleet.regenerateTitle("root")
        XCTAssertEqual(fleet.toasts.toasts.first?.detail, "The thread's machine didn't answer in time.")
    }
}

/// Answers `/v1/runs/root/title/regenerate` from a script.
private final class TitleBackend: Backend, @unchecked Sendable {
    enum Answer {
        case job(state: String, title: String? = nil, message: String? = nil)
        case error(Int, String)
    }

    private let lock = NSLock()
    private var answers: [Answer]
    private let repeatLast: Bool

    init(answers: [Answer], repeatLast: Bool = false) {
        self.answers = answers
        self.repeatLast = repeatLast
    }

    func send(_ method: String, _ path: String, body: JSONValue?) async throws -> Data {
        guard path == "/v1/runs/root/title/regenerate" else { throw APIError.status(404, "not found") }
        let next: Answer? = lock.withLock { repeatLast && answers.count == 1 ? answers.first : (answers.isEmpty ? nil : answers.removeFirst()) }
        switch next {
        case .job(let state, let title, let message)?:
            return try JSONEncoder().encode(JSONValue.object(["id": "job", "state": .string(state), "title": title.map { .string($0) } ?? .null, "message": message.map { .string($0) } ?? .null]))
        case .error(let status, let message)?:
            throw APIError.status(status, message)
        case nil:
            throw APIError.status(404, "not found")
        }
    }

    func stream(_ path: String, lastEventID: Int?) -> AsyncThrowingStream<SSEFrame, Error> {
        AsyncThrowingStream { $0.finish() }
    }

    func setOrg(_ id: String) {}
}
