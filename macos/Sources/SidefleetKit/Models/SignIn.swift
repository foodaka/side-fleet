import Foundation

/// What a sign-in does: the agent's own sign-in, Claude Code's one-year sign-in
/// (`claude setup-token`, kept on the machine), or taking that one-year sign-in off again.
public enum SignInMode: String, Sendable, Hashable, Decodable {
    case login
    case longLived = "long_lived"
    case signOut = "sign_out"

    public init(from decoder: Decoder) throws {
        self = SignInMode(rawValue: try decoder.singleValueContainer().decode(String.self)) ?? .login
    }
}

/// An agent on a machine to sign in: from the Machines banner, a task's inbox item or the
/// task itself.
public struct SignInTarget: Sendable, Hashable, Decodable, Identifiable {
    public var workerID: String
    public var machine: String
    public var agent: AgentID
    public var mode: SignInMode
    public var id: String { workerID + "/" + agent.rawValue + (mode == .login ? "" : "/" + mode.rawValue) }

    public init(workerID: String, machine: String, agent: AgentID, mode: SignInMode = .login) {
        self.workerID = workerID
        self.machine = machine
        self.agent = agent
        self.mode = mode
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        workerID = f.str("worker_id")
        agent = f.opt("agent") ?? .claude
        machine = f.opt("machine") ?? workerID
        mode = f.opt("mode") ?? .login
    }

    public init(worker: Worker, agent: AgentID, mode: SignInMode = .login) {
        self.init(workerID: worker.id, machine: worker.displayName, agent: agent, mode: mode)
    }

    /// The same agent on the same machine, another kind of sign-in.
    public func with(_ mode: SignInMode) -> SignInTarget {
        SignInTarget(workerID: workerID, machine: machine, agent: agent, mode: mode)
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
    public var mode: SignInMode
    /// After removing the one-year sign-in: whether the agent still has a sign-in of its own.
    public var signedIn: Bool?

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
        mode = f.opt("mode") ?? .login
        manual = f.opt("manual") ?? (mode == .longLived ? SignInRules.setupTokenCommand : SignInRules.command(agent))
        signedIn = f.opt("signed_in")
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

    /// "Claude Code on studio is signed out, so studio takes no Claude Code tasks until it's signed
    /// in again." What to run goes under it, once.
    public static func banner(_ t: SignInTarget) -> String {
        let name = Format.agentName(t.agent)
        return "\(name) on \(t.machine) is signed out, so \(t.machine) takes no \(name) tasks until it’s signed in again."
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
        "\(Format.agentName(t.agent)) on \(t.machine) is signed in again · \(resumedText(resumed))"
    }

    static func resumedText(_ n: Int) -> String {
        n == 0 ? "no tasks were waiting" : n == 1 ? "1 task resumed" : "\(n) tasks resumed"
    }

    // MARK: Claude Code's one-year sign-in

    /// What makes a one-year Claude Code token, run on the machine.
    public static let setupTokenCommand = "claude setup-token"
    /// The banner's second button.
    public static let keepButton = "Stay signed in for a year"
    /// The card's offer, on a machine that can keep one and has none.
    public static let keepOffer = "Keep Claude Code signed in for a year"

    /// Whether you may give Claude Code on `worker` a one-year sign-in, or remove one: you may sign
    /// it in, and its Sidefleet can keep the token.
    public static func canKeep(_ worker: Worker?, isOrgOwner: Bool) -> Bool {
        guard let worker, worker.capabilities.agents?.claude != nil, worker.capabilities.canKeepSignedIn else { return false }
        return canStart(worker, agent: .claude, isOrgOwner: isOrgOwner)
    }

    /// About when a token saved at `saved` stops working: a year on.
    public static func ends(_ saved: Date?) -> Date? {
        saved.flatMap { Calendar.current.date(byAdding: .year, value: 1, to: $0) }
    }

    /// "Dec 20, 2027".
    public static func longDate(_ d: Date) -> String {
        d.formatted(.dateTime.month(.abbreviated).day().year())
    }

    /// The banner when the one-year token is what stopped working (running the agent's own
    /// sign-in command there wouldn't help: the token comes first).
    public static func tokenStopped(_ machine: String) -> String {
        "The one-year sign-in Claude Code uses on \(machine) stopped working, so \(machine) takes no Claude Code tasks. Sign in again and it picks them up."
    }

    /// The card's line for a machine's token: what it is, then who saved it and until when.
    public static func tokenRow(_ token: ClaudeToken) -> (title: String, detail: String) {
        guard token.removable else { return ("Claude Code uses a token set outside Sidefleet (`CLAUDE_CODE_OAUTH_TOKEN`)", "") }
        let parts = [token.by.map { "by @\($0)" }, ends(token.savedAt).map { "until \(longDate($0))" }].compactMap { $0 }
        return ("Claude Code signed in for a year", parts.joined(separator: " · "))
    }

    /// The sheet's title.
    public static func title(_ t: SignInTarget) -> String {
        switch t.mode {
        case .login: button(t)
        case .longLived: "Keep \(Format.agentName(t.agent)) signed in on \(t.machine)"
        case .signOut: "Remove the one-year sign-in from \(t.machine)?"
        }
    }

    /// The line under the title. `token` is the one the machine had when the sheet opened.
    public static func intro(_ t: SignInTarget, token: ClaudeToken?) -> String {
        let name = Format.agentName(t.agent)
        switch t.mode {
        case .login:
            return "\(t.machine) runs \(name)’s own sign-in and passes it here. Sidefleet never sees or stores the credentials."
        case .longLived:
            return "Sign in once, and \(t.machine) gets a token that keeps \(name) signed in for a year, with no sign-in to renew in between."
        case .signOut:
            let by = token?.by.map { " by @\($0)" } ?? ""
            let on = token?.savedAt.map { " on \(longDate($0))" } ?? ""
            return "\(name) on \(t.machine) stops using the token saved\(by)\(on)."
        }
    }

    /// What the one-year sign-in means, said before it starts.
    public static func keepPoints(_ t: SignInTarget) -> [String] {
        let name = Format.agentName(t.agent)
        return [
            "Tasks on \(t.machine) run on the Claude account you sign in with, for a year.",
            "The token stays on \(t.machine), in its Sidefleet settings (`worker.env`). Sidefleet’s servers never see it.",
            "You can remove it from \(t.machine) at any time. That doesn’t cancel the token itself, which stays valid until it expires.",
            "\(name)’s claude.ai connectors and Remote Control don’t work with this kind of sign-in.",
        ]
    }

    /// Said under `keepPoints` when the machine already has one.
    public static func replaces(_ t: SignInTarget, token: ClaudeToken) -> String {
        "It replaces the one-year sign-in \(t.machine) has now\(token.savedAt.map { ", saved on \(longDate($0))" } ?? "")."
    }

    /// What removing it means, said before it starts.
    public static func removePoints(_ t: SignInTarget, token: ClaudeToken?) -> [String] {
        let name = Format.agentName(t.agent)
        let until = ends(token?.savedAt).map { "about \(longDate($0))" } ?? "it expires"
        return [
            "If \(name) also has its own sign-in on \(t.machine), tasks carry on with that. If not, \(t.machine) takes no \(name) tasks until you sign in again.",
            "This only takes the token off \(t.machine). The token itself isn’t cancelled and stays valid until \(until).",
        ]
    }

    /// The manual way, for each kind of sign-in.
    public static func manualText(_ t: SignInTarget) -> String {
        t.mode == .longLived
            ? "Or run `\(setupTokenCommand)` on \(t.machine) and add the token to its `worker.env` as `CLAUDE_CODE_OAUTH_TOKEN`"
            : manual(t)
    }

    public static func manualCommand(_ t: SignInTarget) -> String {
        t.mode == .longLived ? setupTokenCommand : command(t.agent)
    }
}
