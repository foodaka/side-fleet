import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// The org's billing on a hosted control plane (`GET /v1/billing`). A port of web/src/lib/sf/billing.ts.
public struct Billing: Sendable, Hashable, Decodable {
    /// Stripe is set up on this control plane and the org can pay (never the self-hosted default org).
    public var enabled: Bool
    public var plan: String
    /// The org has a Stripe customer, so the portal can open.
    public var managed: Bool

    public init(enabled: Bool, plan: String, managed: Bool) {
        self.enabled = enabled
        self.plan = plan
        self.managed = managed
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        enabled = f.bool("enabled")
        plan = f.opt("plan") ?? "free"
        managed = f.bool("managed")
    }

    /// Which buttons follow the plan sentence: only for an owner, only with billing on.
    public static func actions(_ b: Billing?, owner: Bool) -> (upgrade: Bool, manage: Bool) {
        guard owner, let b, b.enabled else { return (false, false) }
        return (b.plan == "free", b.managed)
    }
}

private struct SessionURL: Decodable {
    var url: String
}

extension API {
    /// Nil from an older control plane, which has no billing (404): the same as not enabled.
    public func billing() async throws -> Billing? {
        do {
            return try await get("/v1/billing")
        } catch APIError.status(404, _) {
            return nil
        }
    }

    /// A Stripe Checkout session for Pro (owners only).
    public func billingCheckout() async throws -> URL {
        try Self.sessionURL(try await post("/v1/billing/checkout", ["plan": "pro"]))
    }

    /// A Stripe customer portal session (owners only, once the org has paid).
    public func billingPortal() async throws -> URL {
        try Self.sessionURL(try await post("/v1/billing/portal"))
    }

    /// The browser is sent there, so only an https page.
    private static func sessionURL(_ s: SessionURL) throws -> URL {
        guard let url = URL(string: s.url), url.scheme == "https" else { throw APIError.decoding("Stripe page address") }
        return url
    }
}
