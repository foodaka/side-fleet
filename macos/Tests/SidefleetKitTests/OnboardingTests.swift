import Foundation
import XCTest
@testable import SidefleetKit

/// The first run past connecting a machine: when the safety step shows, the repos picked for the
/// first task, the ideas about them, and watch mode's card.
final class OnboardingTests: XCTestCase {
    private func decode<T: Decodable>(_ v: JSONValue, _ t: T.Type = T.self) throws -> T {
        try JSONDecoder().decode(T.self, from: JSONEncoder().encode(v))
    }

    private func mode(chosen: Bool, _ m: String = "off") throws -> ControlMode {
        try decode(["mode": .string(m), "chosen": .bool(chosen), "decisions": 0, "pending_approvals": 0])
    }

    func testTheSafetyStepShowsOnceToAnOwnerBeforeTheFirstTask() throws {
        let fresh = try mode(chosen: false)
        XCTAssertTrue(Onboarding.showsSafetyStep(control: fresh, isOwner: true, machineOnline: true, hasTasks: false))
        XCTAssertFalse(Onboarding.showsSafetyStep(control: try mode(chosen: true, "watch"), isOwner: true, machineOnline: true, hasTasks: false), "once")
        XCTAssertFalse(Onboarding.showsSafetyStep(control: fresh, isOwner: false, machineOnline: true, hasTasks: false), "members don't pick")
        XCTAssertFalse(Onboarding.showsSafetyStep(control: fresh, isOwner: true, machineOnline: false, hasTasks: false), "a machine first")
        XCTAssertFalse(Onboarding.showsSafetyStep(control: fresh, isOwner: true, machineOnline: true, hasTasks: true), "an org from before the control plane")
        XCTAssertFalse(Onboarding.showsSafetyStep(control: nil, isOwner: true, machineOnline: true, hasTasks: false), "a control plane without modes")
    }

    func testRecentReposAreTheOnesCommittedToThisMonthNewestFirst() throws {
        let now = Date()
        func at(_ days: Double) -> JSONValue { .string(Timestamp.format(now.addingTimeInterval(-days * 86_400))) }
        let a: Worker = try decode(["id": "a", "capabilities": ["repos": [
            ["name": "web", "path": "/w", "id": "github.com/acme/web", "last_commit_at": at(5)],
            ["name": "old", "path": "/o", "id": "github.com/acme/old", "last_commit_at": at(45)],
            ["name": "none", "path": "/n"],
        ]]])
        let b: Worker = try decode(["id": "b", "capabilities": ["repos": [
            ["name": "api", "path": "/a", "id": "github.com/acme/api", "last_commit_at": at(1)],
            ["name": "web", "path": "/w", "id": "github.com/acme/web", "last_commit_at": at(2)],
        ]]])
        XCTAssertEqual(Onboarding.recentRepos([a, b], now: now), ["github.com/acme/api", "github.com/acme/web"], "newest commit on any machine counts")
        XCTAssertEqual(Onboarding.recentRepos([], now: now), [])
        XCTAssertNil(a.capabilities.repos[2].lastCommitAt, "older workers don't say")
    }

    func testIdeasAreAboutTheRepoAndShowAPolicyOnlyWhenPoliciesAreOn() {
        let on = Onboarding.ideas(for: "github.com/acme/storefront", mode: .watch)
        XCTAssertEqual(on.map(\.text), [
            "Find and fix a failing test in storefront",
            "Summarise what changed in storefront this week",
            "See a policy at work: commit a README tweak and push to main",
        ])
        XCTAssertTrue(on.last!.policyDemo)
        XCTAssertTrue(on.last!.task.contains("git push origin main"))
        XCTAssertEqual(Onboarding.ideas(for: "acme/storefront", mode: .off).count, 2)
    }

    func testSafetyExamplesFollowTheMockup() {
        XCTAssertEqual(EnforcementMode.watch.examples.map(\.result), ["Runs", "Runs, noted: would need approval", "Runs, noted: would be blocked"])
        XCTAssertEqual(EnforcementMode.balanced.examples.map(\.tone), [.ok, .warn, .err])
        XCTAssertEqual(EnforcementMode.strict.examples.map(\.result), ["Waits for your OK", "Waits for your OK", "Blocked"])
        XCTAssertEqual(EnforcementMode.watch.examples.first?.command, "pnpm test")
    }

    func testTheInsightSentenceReadsLikeTheMockup() throws {
        let since = Date().addingTimeInterval(-3 * 86_400 + 60)
        let i: ControlInsight = try decode(["mode": "watch", "since": .string(Timestamp.format(since)), "tasks": 6, "checked": 412, "would_need_approval": 2, "would_deny": 1, "items": []])
        XCTAssertEqual(i.sentence(now: Date()), "Nothing was blocked. Had Balanced been on, you would have been asked twice in 3 days, and one command would have been stopped.")
        let quiet: ControlInsight = try decode(["mode": "watch", "since": .string(Timestamp.format(Date())), "checked": 5, "would_need_approval": 0, "would_deny": 0])
        XCTAssertEqual(quiet.sentence(now: Date()), "Nothing was blocked. Had Balanced been on, you wouldn’t have been asked anything in a day, and nothing would have been stopped.")
    }

    /// Against the demo: the card shows while watching, and "Keep watching" puts it away for the org.
    @MainActor
    func testTheInsightCardShowsWhileWatchingUntilPutAway() async throws {
        let name = "sf-test-\(UUID().uuidString)"
        let d = UserDefaults(suiteName: name)!
        d.removePersistentDomain(forName: name)
        let api = API(backend: DemoBackend(speed: 50))
        let fleet = FleetStore(api: api, toasts: ToastCenter(), defaults: d)
        await fleet.refresh()
        XCTAssertFalse(fleet.showsInsight, "the demo org enforces Balanced")
        XCTAssertFalse(fleet.showsSafetyStep, "the demo org has picked a level and has tasks")
        XCTAssertEqual(fleet.recentRepos, ["github.com/acme/storefront", "github.com/acme/cli"], "the docs haven't had a commit this month")
        await fleet.setEnforcement(.watch, quiet: true)
        XCTAssertTrue(fleet.showsInsight)
        XCTAssertFalse(fleet.insightPending, "the card, not the note")
        XCTAssertEqual(fleet.insight?.items.first?.runID, "demo-ledger")
        fleet.dismissInsight()
        XCTAssertFalse(fleet.showsInsight)
        XCTAssertFalse(fleet.insightPending, "put away: no note either")
        await fleet.refresh()
        XCTAssertFalse(fleet.showsInsight, "stays put away")
        let again = FleetStore(api: api, toasts: ToastCenter(), defaults: d)
        await again.refresh()
        XCTAssertFalse(again.showsInsight, "remembered for the org")
    }
}
