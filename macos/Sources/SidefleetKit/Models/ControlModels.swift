import Foundation

// The control plane's enforcement mode and what watch mode saw (docs/API.md, "Enforcement modes").

/// How hard the org's policies bite. `off` until someone picks one.
public enum EnforcementMode: String, Sendable, Hashable, CaseIterable, Identifiable {
    case off, watch, balanced, strict

    public var id: String { rawValue }

    init(raw: String?) { self = EnforcementMode(rawValue: raw ?? "") ?? .off }

    /// What the safety step calls it.
    public var title: String {
        switch self {
        case .off: "Off"
        case .watch: "Watch only"
        case .balanced: "Balanced"
        case .strict: "Strict"
        }
    }

    /// The sidebar's chip.
    public var chip: String {
        switch self {
        case .off: "Off"
        case .watch: "Watching"
        case .balanced: "Balanced"
        case .strict: "Strict"
        }
    }

    /// The line under the composer: what a task may do. Nil when nothing is checked.
    public var summary: (lead: String, rest: String)? {
        switch self {
        case .off: nil
        case .watch: ("Watch only:", "nothing is blocked; Sidefleet notes what Balanced would stop.")
        case .balanced: ("Balanced:", "destructive actions are blocked and production needs your OK.")
        case .strict: ("Strict:", "every command outside reading and editing files waits for your OK.")
        }
    }

    /// The modes someone may pick (turning it off again is for the web page).
    public static let choices: [EnforcementMode] = [.watch, .balanced, .strict]
}

public struct PolicyRef: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var name: String

    public init(id: String, name: String) {
        self.id = id
        self.name = name
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = f.str("id")
        name = f.str("name")
    }
}

/// `GET /v1/control/mode`, and what `PUT` answers.
public struct ControlMode: Sendable, Hashable, Decodable {
    public var mode: EnforcementMode
    /// The org has been through the safety step.
    public var chosen: Bool
    public var chosenAt: Date?
    /// Seeded policies someone changed by hand: presets leave them alone.
    public var edited: [PolicyRef]
    /// Tool calls checked so far.
    public var decisions: Int
    public var pendingApprovals: Int
    /// From `PUT`: the hand-edited policies the preset left as they were.
    public var skipped: [PolicyRef]
    /// The org's plan; nil from an older control plane.
    public var plan: String?
    /// What the plan includes; nil (an older control plane) means everything.
    public var entitlements: Entitlements?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        mode = EnforcementMode(raw: f.opt("mode"))
        chosen = f.bool("chosen")
        chosenAt = f.date("chosen_at")
        edited = f.opt("edited") ?? []
        decisions = f.int("decisions")
        pendingApprovals = f.int("pending_approvals")
        skipped = f.opt("skipped") ?? []
        plan = f.opt("plan")
        entitlements = f.opt("entitlements")
    }
}

/// What an org's plan includes. Everything, unless the control plane gates plans
/// (`SIDEFLEET_PLAN_GATES`) and the org isn't on Team.
public struct Entitlements: Sendable, Hashable, Decodable {
    /// Balanced and Strict.
    public var enforcement: Bool
    /// Adding policies of its own (editing the ones it has stays open).
    public var customPolicies: Bool
    public var auditExport: Bool

    public static let all = Entitlements(enforcement: true, customPolicies: true, auditExport: true)

    public init(enforcement: Bool, customPolicies: Bool, auditExport: Bool) {
        self.enforcement = enforcement
        self.customPolicies = customPolicies
        self.auditExport = auditExport
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        enforcement = f.opt("enforcement") ?? true
        customPolicies = f.opt("custom_policies") ?? true
        auditExport = f.opt("audit_export") ?? true
    }

    /// The modes the org can't switch to. The one it's in is never locked.
    public func lockedModes(current: EnforcementMode) -> Set<EnforcementMode> {
        enforcement ? [] : Set([EnforcementMode.balanced, .strict].filter { $0 != current })
    }

    /// Leaving `from` for `to` can't be undone on this plan, so the app asks first.
    public func leavingForGood(from: EnforcementMode, to: EnforcementMode) -> Bool {
        !enforcement && from != to && (from == .balanced || from == .strict)
    }

    public static let plansURL = URL(string: "https://www.sidefleet.xyz/#pricing")!
    public static let enforcementLine = "Balanced and Strict are part of the Team plan."
    public static let customPoliciesLine = "Adding your own policies is part of the Team plan."
    public static let auditExportLine = "Exporting the audit log is part of the Team plan. Viewing and checking it stay free."

    /// The question before leaving Balanced or Strict for good.
    public static func leaveQuestion(to: EnforcementMode) -> (title: String, message: String) {
        ("Switch to \(to.title)?", "This org's plan doesn't include Balanced or Strict, so you won't be able to switch back.")
    }
}

/// One call watch mode would have held or blocked.
public struct InsightItem: Sendable, Hashable, Decodable {
    /// `would_need_approval` or `would_deny`.
    public var outcome: String
    public var command: String
    public var tool: String
    public var task: String
    public var runID: String?
    public var policy: PolicyRef?

    public var wouldBlock: Bool { outcome == "would_deny" }
    public var label: String { wouldBlock ? "Would be blocked" : "Would need your OK" }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        outcome = f.str("outcome")
        command = f.str("command")
        tool = f.str("tool")
        task = f.str("task")
        runID = f.opt("run_id")
        policy = f.opt("policy")
    }
}

/// `GET /v1/control/insight`: what the policies saw while only watching.
public struct ControlInsight: Sendable, Hashable, Decodable {
    public var mode: EnforcementMode
    public var since: Date?
    public var tasks: Int
    public var checked: Int
    public var wouldNeedApproval: Int
    public var wouldDeny: Int
    public var items: [InsightItem]

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        mode = EnforcementMode(raw: f.opt("mode"))
        since = f.date("since")
        tasks = f.int("tasks")
        checked = f.int("checked")
        wouldNeedApproval = f.int("would_need_approval")
        wouldDeny = f.int("would_deny")
        items = f.opt("items") ?? []
    }

    /// Commands Balanced would have held or stopped.
    public var flagged: Int { wouldNeedApproval + wouldDeny }
    /// The card shows once one command was flagged, or a few were checked with nothing to flag.
    public var worthShowing: Bool { flagged > 0 || checked >= Self.quietThreshold }
    public static let quietThreshold = 3
    /// What Overview says until then.
    public static let pendingNote = "Watch only is on. What Balanced would have held or stopped shows here as soon as it flags a command, or after \(quietThreshold) commands are checked."
}

/// Where "Always allow" stops asking.
public enum AlwaysScope: String, Sendable, Hashable {
    /// Tasks in this repo.
    case repo
    /// This agent, in any repo.
    case agent

    public var title: String {
        switch self {
        case .repo: "Always allow in this repo"
        case .agent: "Always allow for this agent"
        }
    }
}

/// What you can do about a held tool call. The task's thread and the Approvals page offer the
/// same, in this order (as the web app's ApprovalChoices does).
public enum ApprovalChoice: Hashable, Sendable {
    case approve, always(AlwaysScope), deny

    /// A call a policy held: Approve once, Always allow in this repo (when it was made in one),
    /// Always allow for this agent (when there is one), Deny. "Ask me": Approve and Deny.
    public static func choices(held: Bool, repo: Bool = true, agent: Bool = true) -> [ApprovalChoice] {
        guard held else { return [.approve, .deny] }
        return [.approve] + (repo ? [.always(.repo)] : []) + (agent ? [.always(.agent)] : []) + [.deny]
    }

    public func title(held: Bool) -> String {
        switch self {
        case .approve: held ? "Approve once" : "Approve"
        case .always(let s): s.title
        case .deny: "Deny"
        }
    }

    public var busyTitle: String {
        switch self {
        case .approve: "Approving…"
        case .always: "Allowing…"
        case .deny: "Denying…"
        }
    }
}

/// `POST /v1/approvals/:id/always`: the approval, approved, and the narrow policy it added.
public struct AlwaysAllowed: Sendable, Hashable, Decodable {
    public var approval: ApprovalDecision?
    public var policy: PolicyRef?

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        approval = f.opt("approval")
        policy = f.opt("policy")
    }
}
