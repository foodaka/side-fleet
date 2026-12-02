import Foundation
import XCTest
@testable import SidefleetKit

/// `/v1/billing` and the Machines screen's buttons, against a stand-in control plane.
@MainActor
final class BillingTests: XCTestCase {
    private func org(role: String = "owner", plan: String = "free", limits: Bool = true) throws -> Org {
        let json = #"{"id":"o1","name":"Acme","slug":"acme","plan":"\#(plan)","role":"\#(role)","limits":\#(limits ? #"{"machines":2,"parallel_runs":2}"# : "null")}"#
        return try JSONDecoder().decode(Org.self, from: Data(json.utf8))
    }

    func testDecodesBilling() throws {
        let b = try JSONDecoder().decode(Billing.self, from: Data(#"{"enabled":true,"plan":"pro","managed":true}"#.utf8))
        XCTAssertEqual(b, Billing(enabled: true, plan: "pro", managed: true))
        let bare = try JSONDecoder().decode(Billing.self, from: Data("{}".utf8))
        XCTAssertEqual(bare, Billing(enabled: false, plan: "free", managed: false))
    }

    func testWhichButtonShows() {
        func a(_ b: Billing?, owner: Bool = true) -> [Bool] { let x = Billing.actions(b, owner: owner); return [x.upgrade, x.manage] }
        XCTAssertEqual(a(Billing(enabled: true, plan: "free", managed: false)), [true, false])
        XCTAssertEqual(a(Billing(enabled: true, plan: "pro", managed: true)), [false, true])
        // Paid once and cancelled: subscribe again, or see the old invoices.
        XCTAssertEqual(a(Billing(enabled: true, plan: "free", managed: true)), [true, true])
        // Pro set by an operator, no Stripe customer: nothing to press.
        XCTAssertEqual(a(Billing(enabled: true, plan: "pro", managed: false)), [false, false])
        XCTAssertEqual(a(Billing(enabled: false, plan: "free", managed: true)), [false, false])
        XCTAssertEqual(a(Billing(enabled: true, plan: "free", managed: true), owner: false), [false, false])
        XCTAssertEqual(a(nil), [false, false])
    }

    func testStoreAsksOnlyForAnOwnedOrgWithLimits() async throws {
        let backend = BillingBackend(answer: ["enabled": true, "plan": "free", "managed": false])
        let store = BillingStore(api: API(backend: backend))
        let owner = try org()
        await store.load(org: owner)
        XCTAssertEqual(store.actions(for: owner).upgrade, true)
        XCTAssertEqual(store.actions(for: owner).manage, false)
        // Once the webhook makes it Pro, the old answer no longer counts until asked again.
        let pro = try org(plan: "pro")
        XCTAssertEqual(store.actions(for: pro).upgrade, false)

        await store.load(org: try org(role: "member"))
        await store.load(org: try org(limits: false))
        XCTAssertEqual(backend.seen, ["GET /v1/billing"], "members and the default org never ask")
        XCTAssertNil(store.billing)

        await store.load(org: owner)
        let url = await store.session(manage: false, toasts: ToastCenter())
        XCTAssertEqual(url?.absoluteString, "https://checkout.stripe.test/c/pay/cs_1")
        XCTAssertEqual(backend.bodies.last, ["plan": "pro"])
        let portal = await store.session(manage: true, toasts: ToastCenter())
        XCTAssertEqual(portal?.absoluteString, "https://billing.stripe.test/p/session/bps_1")
    }

    func testOlderControlPlaneMeansNoBilling() async throws {
        let store = BillingStore(api: API(backend: BillingBackend(answer: nil)))
        let owner = try org()
        await store.load(org: owner)
        XCTAssertNil(store.billing)
        XCTAssertEqual(store.actions(for: owner).upgrade, false)
    }

    func testRefusedSessionShowsTheError() async throws {
        let toasts = ToastCenter()
        let store = BillingStore(api: API(backend: BillingBackend(answer: ["enabled": true, "plan": "free", "managed": false], refuse: true)))
        let url = await store.session(manage: false, toasts: toasts)
        XCTAssertNil(url)
        XCTAssertEqual(toasts.toasts.first?.title, "Could not open checkout")
    }

    func testDemoHasNoBilling() async throws {
        let api = API(backend: DemoBackend(speed: 50))
        let b = try await api.billing()
        XCTAssertEqual(b?.enabled, false)
    }
}

/// Answers `/v1/billing` (404 with no answer) and the two session calls.
private final class BillingBackend: Backend, @unchecked Sendable {
    private let lock = NSLock()
    private var calls: [String] = []
    private var sent: [JSONValue] = []
    private let answer: JSONValue?
    private let refuse: Bool

    init(answer: JSONValue?, refuse: Bool = false) {
        self.answer = answer
        self.refuse = refuse
    }

    var seen: [String] { lock.withLock { calls } }
    var bodies: [JSONValue] { lock.withLock { sent } }

    func send(_ method: String, _ path: String, body: JSONValue?) async throws -> Data {
        lock.withLock {
            calls.append("\(method) \(path)")
            if let body { sent.append(body) }
        }
        switch (method, path) {
        case ("GET", "/v1/billing"):
            guard let answer else { throw APIError.status(404, "not found") }
            return try JSONEncoder().encode(answer)
        case ("POST", "/v1/billing/checkout"):
            if refuse { throw APIError.status(502, "Stripe did not answer as expected; try again in a minute") }
            return try JSONEncoder().encode(JSONValue.object(["url": "https://checkout.stripe.test/c/pay/cs_1"]))
        case ("POST", "/v1/billing/portal"):
            return try JSONEncoder().encode(JSONValue.object(["url": "https://billing.stripe.test/p/session/bps_1"]))
        default:
            throw APIError.status(404, "not found")
        }
    }

    func stream(_ path: String, lastEventID: Int?) -> AsyncThrowingStream<SSEFrame, Error> {
        AsyncThrowingStream { $0.finish() }
    }

    func setOrg(_ id: String) {}
}
