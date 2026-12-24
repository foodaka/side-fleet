import Foundation
import Observation

/// Commands held for an OK that you may give, for answering them from the task list without opening
/// each task. The ones that run out first come first.
@MainActor
@Observable
public final class HeldStore {
    public private(set) var items: [ControlApproval] = []
    /// What is being carried out, by approval id.
    public private(set) var deciding: [String: ApprovalChoice] = [:]

    @ObservationIgnored private let fleet: FleetStore
    /// Answered here: a list fetched before the answer landed must not bring them back.
    @ObservationIgnored private var answered: Set<String> = []

    public init(fleet: FleetStore) { self.fleet = fleet }

    /// The tasks these cards stand for, which the list needn't show again.
    public var taskIDs: Set<String> { Set(items.compactMap(\.taskID)) }

    /// Look again. Asks the control plane only when it says something waits.
    public func refresh() async {
        guard fleet.waitingApprovals > 0 || (fleet.control?.pendingApprovals ?? 0) > 0 else {
            if !items.isEmpty { items = [] }
            return
        }
        // An older control plane has no such list; the tasks themselves still say they wait.
        guard let page = try? await fleet.api.controlApprovals(status: "pending") else { return }
        let next = page.approvals
            .filter { $0.isPending && $0.canDecide && !answered.contains($0.id) }
            .sorted { ($0.expiresAt ?? .distantFuture, $0.id) < ($1.expiresAt ?? .distantFuture, $1.id) }
        if next != items { items = next }
    }

    public func reset() {
        items = []
        deciding = [:]
        answered = []
    }

    /// Carry out a choice. Returns whether it stood.
    @discardableResult
    public func choose(_ a: ControlApproval, _ choice: ApprovalChoice) async -> Bool {
        guard deciding[a.id] == nil else { return false }
        deciding[a.id] = choice
        defer { deciding[a.id] = nil }
        do {
            switch choice {
            case .approve: _ = try await fleet.api.decideControlApproval(a.id, approve: true)
            case .deny: _ = try await fleet.api.decideControlApproval(a.id, approve: false)
            case .always(let scope):
                let r = try await fleet.api.alwaysAllow(approval: a.id, scope: scope)
                fleet.toasts.show("Allowed, and won’t ask again", detail: r.policy?.name)
            }
            answered.insert(a.id)
            items.removeAll { $0.id == a.id }
            await fleet.refresh()
            return true
        } catch {
            fleet.toasts.error(choice == .deny ? "Could not deny" : "Could not approve", error)
            // Someone else answered, or it ran out: the list says which are left.
            if let status = (error as? APIError)?.httpStatus, [404, 409, 410].contains(status) {
                answered.insert(a.id)
                items.removeAll { $0.id == a.id }
            }
            return false
        }
    }
}
