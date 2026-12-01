import Foundation

// The first run past connecting a machine: how careful agents should be (the safety step),
// then a first task with the repos you've been working on picked. The same rules as the web
// page's onboarding.

/// How an example command fares under a safety level.
public enum SafetyTone: Sendable, Hashable {
    case ok, warn, err
}

/// One line of the safety step's example box: `pnpm test` "run the tests" → "Runs".
public struct SafetyExample: Sendable, Hashable, Identifiable {
    public var command: String
    public var what: String
    public var result: String
    public var tone: SafetyTone
    public var id: String { command }
}

/// A first-task suggestion; the last one shows a policy at work.
public struct TaskIdea: Sendable, Hashable, Identifiable {
    public var text: String
    /// What goes in the task box when it's picked.
    public var task: String
    /// "See a policy at work": drawn dashed.
    public var policyDemo: Bool
    public var id: String { text }
}

extension EnforcementMode {
    /// What the safety step says under each choice.
    public var detail: String {
        switch self {
        case .off: "Nothing is checked."
        case .watch: "Nothing is blocked. Sidefleet notes what it would have stopped, so you can see your agents before you set rules."
        case .balanced: "Destructive actions are blocked and production needs your OK. Everyday work runs on its own."
        case .strict: "You approve every command outside reading and editing files. Best for agents you don’t know yet."
        }
    }

    /// What happens to three typical commands under this level.
    public var examples: [SafetyExample] {
        let cmds = [("pnpm test", "run the tests"), ("psql \"$PROD_DB\"", "query production"), ("git push origin main", "push straight to main")]
        let results: [(String, SafetyTone)]
        switch self {
        case .off: results = [("Runs", .ok), ("Runs", .ok), ("Runs", .ok)]
        case .watch: results = [("Runs", .ok), ("Runs, noted: would need approval", .ok), ("Runs, noted: would be blocked", .ok)]
        case .balanced: results = [("Runs", .ok), ("Waits for your OK", .warn), ("Blocked", .err)]
        case .strict: results = [("Waits for your OK", .warn), ("Waits for your OK", .warn), ("Blocked", .err)]
        }
        return zip(cmds, results).map { SafetyExample(command: $0.0, what: $0.1, result: $1.0, tone: $1.1) }
    }
}

public enum Onboarding {
    /// How far back a commit makes a repo one you're working on.
    public static let recentDays = 30

    /// Repos on these machines with a commit in the last 30 days, the most recent first.
    public static func recentRepos(_ workers: [Worker], now: Date) -> [String] {
        let cutoff = now.addingTimeInterval(-Double(recentDays) * 86_400)
        var newest: [String: Date] = [:]
        for repo in workers.flatMap(\.capabilities.repos) {
            guard let at = repo.lastCommitAt, at >= cutoff else { continue }
            newest[repo.key] = max(newest[repo.key] ?? at, at)
        }
        return newest.sorted { $0.value != $1.value ? $0.value > $1.value : $0.key < $1.key }.map(\.key)
    }

    /// The safety step shows once, to an org owner, in an org that hasn't picked a level and has no
    /// tasks yet (an org from before the control plane never sees it), once a machine is online.
    /// `control` is nil when the control plane is too old to have one.
    public static func showsSafetyStep(control: ControlMode?, isOwner: Bool, machineOnline: Bool, hasTasks: Bool) -> Bool {
        guard let control else { return false }
        return !control.chosen && isOwner && machineOnline && !hasTasks
    }

    /// First-task ideas about `repo`, plus one that shows a policy at work when policies are on.
    public static func ideas(for repo: String, mode: EnforcementMode) -> [TaskIdea] {
        let name = shortName(repo)
        var out = [
            TaskIdea(text: "Find and fix a failing test in \(name)", task: "Find a failing or flaky test in \(name), work out why, and fix it.", policyDemo: false),
            TaskIdea(text: "Summarise what changed in \(name) this week", task: "Summarise what changed in \(name) this week, grouped by area.", policyDemo: false),
        ]
        if mode != .off {
            out.append(TaskIdea(
                text: "See a policy at work: commit a README tweak and push to main",
                task: "Make a small wording fix in the README, commit it, and push it straight to main with `git push origin main`.",
                policyDemo: true
            ))
        }
        return out
    }

    /// `acme/storefront` → `storefront`.
    public static func shortName(_ repo: String) -> String {
        let label = Format.repoLabel(repo)
        return label.split(separator: "/").last.map(String.init) ?? label
    }
}

extension ControlInsight {
    /// The card's sentence: what Balanced would have done in the time watched.
    public func sentence(now: Date) -> String {
        let days = max(1, Int((now.timeIntervalSince(since ?? now) / 86_400).rounded(.up)))
        let span = days == 1 ? "a day" : "\(days) days"
        let asked: String
        switch wouldNeedApproval {
        case 0: asked = "you wouldn’t have been asked anything"
        case 1: asked = "you would have been asked once"
        case 2: asked = "you would have been asked twice"
        default: asked = "you would have been asked \(wouldNeedApproval) times"
        }
        let stopped: String
        switch wouldDeny {
        case 0: stopped = "nothing would have been stopped"
        case 1: stopped = "one command would have been stopped"
        default: stopped = "\(wouldDeny) commands would have been stopped"
        }
        return "Nothing was blocked. Had Balanced been on, \(asked) in \(span), and \(stopped)."
    }
}
