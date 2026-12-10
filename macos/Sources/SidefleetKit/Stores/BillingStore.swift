import Foundation
import Observation

/// The Machines screen's Upgrade to Pro and Manage billing buttons. A port of
/// web/src/lib/sf/ui/PlanLine.svelte's state: asked again when the org or its plan changes.
@MainActor
@Observable
public final class BillingStore {
    public private(set) var billing: Billing?
    /// A session is being made; the buttons wait.
    public private(set) var going = false
    @ObservationIgnored private var loadedFor = ""
    @ObservationIgnored private let api: API

    public init(api: API) { self.api = api }

    /// What to ask about: an org with plan limits (never the self-hosted default org) you own.
    nonisolated public static func key(_ org: Org?) -> String {
        guard let org, org.limits != nil, org.role == "owner" else { return "" }
        return "\(org.id):\(org.plan)"
    }

    public func actions(for org: Org?) -> (upgrade: Bool, manage: Bool) {
        let key = Self.key(org)
        return Billing.actions(key.isEmpty || key != loadedFor ? nil : billing, owner: org?.role == "owner")
    }

    public func load(org: Org?) async {
        let key = Self.key(org)
        guard !key.isEmpty else {
            loadedFor = ""
            billing = nil
            return
        }
        let b = try? await api.billing()
        billing = b
        loadedFor = key
    }

    /// The Stripe page to open in the browser, or nil with the error shown.
    public func session(manage: Bool, toasts: ToastCenter) async -> URL? {
        going = true
        defer { going = false }
        do {
            return manage ? try await api.billingPortal() : try await api.billingCheckout()
        } catch {
            toasts.error(manage ? "Could not open billing" : "Could not open checkout", error)
            return nil
        }
    }
}
