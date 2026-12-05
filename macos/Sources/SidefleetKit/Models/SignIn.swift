import Foundation

/// An agent on a machine to sign in: from the Machines banner, a task's inbox item or the
/// task itself.
public struct SignInTarget: Sendable, Hashable, Decodable, Identifiable {
    public var workerID: String
    public var machine: String
    public var agent: AgentID
    public var id: String { workerID + "/" + agent.rawValue }

    public init(workerID: String, machine: String, agent: AgentID) {
        self.workerID = workerID
        self.machine = machine
        self.agent = agent
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        workerID = f.str("worker_id")
        agent = f.opt("agent") ?? .claude
        machine = f.opt("machine") ?? workerID
    }

    public init(worker: Worker, agent: AgentID) {
        self.init(workerID: worker.id, machine: worker.displayName, agent: agent)
    }
}

/// A sign-in on a machine as the control plane relays it (`GET /v1/sign-ins/{id}`). The link
/// and the code are sensitive: kept only while it is going.
public struct SignInSession: Sendable, Hashable, Decodable {
    public var id: String
    public var agent: AgentID
    public var machine: String
    public var workerID: String
    /// `waiting`, `starting`, `link`, `needs_code`, `working`, `done` or `failed`.
    public var state: String
    public var link: String?
    /// A code to type on the sign-in page (device sign-in).
    public var userCode: String?
    public var message: String?
    /// Tasks that waited for this agent and can start again.
    public var resumed: Int
    /// What to run on the machine instead.
    public var manual: String

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = try f.req("id")
        agent = f.opt("agent") ?? .claude
        machine = f.str("machine")
        workerID = f.str("worker_id")
        state = f.opt("state") ?? "waiting"
        link = f.opt("link")
        userCode = f.opt("user_code")
        message = f.opt("message")
        resumed = f.int("resumed")
        manual = f.opt("manual") ?? SignInRules.command(agent)
    }

    public var finished: Bool { state == "done" || state == "failed" }
}

/// Words and rules for signed-out agents, shared by the banner, the inbox, the thread and the sheet.
public enum SignInRules {
    /// The agent's own sign-in, as the person would run it on the machine.
    public static func command(_ agent: AgentID) -> String {
        switch agent {
        case .claude: "claude auth login"
        case .codex: "codex login"
        case .opencode: "opencode auth login"
        case .antigravity: "agy acp --login"
        }
    }

    /// "Claude Code on studio is signed out. Run `claude auth login` on studio, then it picks tasks up again."
    public static func banner(_ t: SignInTarget) -> String {
        "\(Format.agentName(t.agent)) on \(t.machine) is signed out. Run `\(command(t.agent))` on \(t.machine), then it picks tasks up again."
    }

    public static func button(_ t: SignInTarget) -> String { "Sign in to \(Format.agentName(t.agent)) on \(t.machine)" }

    public static func manual(_ t: SignInTarget) -> String { "Or run `\(command(t.agent))` on \(t.machine)" }

    /// Every machine that has `agent` (in `workers`) has it signed out: nothing can take its tasks.
    public static func signedOutEverywhere(_ agent: AgentID, in workers: [Worker]) -> Bool {
        let with = workers.filter { $0.hasAgent(agent) }
        return !with.isEmpty && with.allSatisfy { $0.isSignedOut(agent) }
    }

    /// Whether you may sign `agent` in on `worker` from here: its owner may (an org owner, on a
    /// machine nobody owns), on a build that can, and never opencode (it asks for a provider first).
    public static func canStart(_ worker: Worker?, agent: AgentID, isOrgOwner: Bool) -> Bool {
        guard let worker, agent != .opencode, worker.capabilities.canSignIn else { return false }
        return worker.owner == nil ? isOrgOwner : worker.mine
    }

    /// The machines' signed-out agents, as banners: `(worker, agent)` targets.
    public static func targets(in workers: [Worker]) -> [SignInTarget] {
        workers.flatMap { w in w.capabilities.signedOut.map { SignInTarget(worker: w, agent: $0.agent) } }
    }

    /// The line the sheet ends on when it worked.
    public static func done(_ t: SignInTarget, resumed: Int) -> String {
        let tasks = resumed == 1 ? "1 task resumed" : "\(resumed) tasks resumed"
        return "\(Format.agentName(t.agent)) on \(t.machine) is signed in again · \(tasks)"
    }
}
