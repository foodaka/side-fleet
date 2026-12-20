import Foundation
import Observation

// Signing an agent in on a machine from the app: its worker runs the agent's own sign-in and
// relays the link (and, when the CLI asks, the code). A port of the page's sign-in dialog.
// Claude Code can also get a one-year sign-in (`claude setup-token`, the token kept on the
// machine), and lose it again; both say what they do and wait for a go-ahead first.

extension API {
    /// Ask machine `worker` to sign `agent` in (or, for Claude Code, give it a one-year sign-in or
    /// take that off). Only the machine's owner may.
    public func startSignIn(worker: String, agent: AgentID, mode: SignInMode = .login) async throws -> SignInSession {
        try await post("/v1/workers/\(Self.pathPart(worker))/sign-in", ["agent": .string(agent.rawValue), "mode": .string(mode.rawValue)])
    }

    public func signIn(id: String) async throws -> SignInSession { try await get("/v1/sign-ins/\(Self.pathPart(id))") }

    /// The code the sign-in page shows, for the machine to type into the CLI.
    public func sendSignInCode(id: String, code: String) async throws -> SignInSession {
        try await post("/v1/sign-ins/\(Self.pathPart(id))/code", ["code": .string(code)])
    }

    public func cancelSignIn(id: String) async throws { try await call("POST", "/v1/sign-ins/\(Self.pathPart(id))/cancel") }
}

/// One sign-in, from asking the machine to the end: polls the control plane every second.
@MainActor
@Observable
public final class SignInModel {
    public let target: SignInTarget
    /// The one-year token the machine had when the sheet opened: removing it doesn't change
    /// what's said about it.
    public let token: ClaudeToken?
    private let api: API
    private let pollEvery: Duration
    /// Opens the sign-in link in the browser, once, when it arrives.
    @ObservationIgnored private let openLink: @MainActor (URL) -> Void

    public private(set) var session: SignInSession?
    /// Why it couldn't be asked for or followed (not the machine's own failure, which is in `session`).
    public private(set) var error: String?
    /// The code typed into the sheet.
    public var code = ""
    public private(set) var sending = false
    /// The person went ahead with a one-year sign-in or a removal (the regular one needs no go-ahead).
    public private(set) var confirmed = false
    /// When a one-year sign-in finished, for the date it lasts until.
    public private(set) var doneAt: Date?
    @ObservationIgnored private var poller: Task<Void, Never>?
    @ObservationIgnored private var opened = false

    public init(target: SignInTarget, api: API, token: ClaudeToken? = nil, pollEvery: Duration = .seconds(1), openLink: @escaping @MainActor (URL) -> Void) {
        self.target = target
        self.token = token
        self.api = api
        self.pollEvery = pollEvery
        self.openLink = openLink
    }

    /// `asking` until the control plane answers, then the session's state.
    public var state: String { error != nil ? "failed" : (session?.state ?? "asking") }
    /// A one-year sign-in or a removal that hasn't been gone ahead with yet.
    public var awaitingGoAhead: Bool { target.mode != .login && !confirmed }
    /// Removing the one-year sign-in left the agent with no sign-in at all.
    public var signedOutAfter: Bool { target.mode == .signOut && state == "done" && session?.signedIn == false }
    public var finished: Bool { error != nil || (session?.finished ?? false) }
    public var link: URL? { session?.link.flatMap(URL.init(string:)) }
    public var canSend: Bool { state == "needs_code" && !code.trimmingCharacters(in: .whitespaces).isEmpty && !sending }

    /// What the sheet says now.
    public var headline: String {
        let name = Format.agentName(target.agent)
        let m = target.machine
        if target.mode == .signOut {
            switch state {
            case "done":
                return session?.signedIn == false
                    ? "Removed. \(name) on \(m) is signed out now, so it takes no \(name) tasks until you sign in again."
                    : "Removed. \(name) on \(m) uses its own sign-in now."
            case "failed": return error ?? session?.message ?? "The token wasn’t removed."
            default: return "Removing it from \(m)…"
            }
        }
        switch state {
        case "asking", "waiting", "starting": return "Asking \(m) to start \(name)’s sign-in…"
        case "link": return "Finish signing in on the page that opened."
        case "needs_code": return "Paste the code the sign-in page shows."
        case "working": return target.mode == .longLived ? "Finishing the sign-in on \(m)…" : "Signing in…"
        case "done":
            guard target.mode == .longLived else { return SignInRules.done(target, resumed: session?.resumed ?? 0) }
            let until = SignInRules.ends(doneAt).map(SignInRules.longDate) ?? "a year from now"
            let resumed = session?.resumed ?? 0
            return "\(name) on \(m) stays signed in until about \(until)\(resumed > 0 ? " · " + SignInRules.resumedText(resumed) : "")"
        default: return error ?? session?.message ?? "The sign-in didn’t finish."
        }
    }

    /// Said while it starts, when signing in the regular way also takes the one-year sign-in off.
    public var replacingNote: String? {
        guard target.mode == .login, token?.removable == true, ["asking", "waiting", "starting"].contains(state) else { return nil }
        let name = Format.agentName(target.agent)
        return "Once you’re signed in, the one-year sign-in is taken off \(target.machine), and \(name) uses this sign-in instead."
    }

    /// Go ahead with a one-year sign-in or a removal.
    public func begin() {
        confirmed = true
        start()
    }

    /// Ask the machine, then follow along until it ends.
    public func start() {
        poller?.cancel()
        error = nil
        session = nil
        doneAt = nil
        code = ""
        opened = false
        poller = Task { [weak self] in await self?.run() }
    }

    private func run() async {
        do {
            var s = try await api.startSignIn(worker: target.workerID, agent: target.agent, mode: target.mode)
            update(s)
            while !s.finished, !Task.isCancelled {
                try await Task.sleep(for: pollEvery)
                s = try await api.signIn(id: s.id)
                update(s)
            }
        } catch is CancellationError {
        } catch {
            self.error = error.localizedDescription
        }
    }

    private func update(_ s: SignInSession) {
        var s = s
        if s.finished {
            // Over: nothing sensitive stays around.
            s.link = nil
            s.userCode = nil
            code = ""
        }
        if s.state == "done", doneAt == nil { doneAt = Date() }
        session = s
        if !opened, let url = link {
            opened = true
            openLink(url)
        }
    }

    /// Open the sign-in page again.
    public func reopen() {
        if let url = link { openLink(url) }
    }

    public func send() async {
        guard canSend, let id = session?.id else { return }
        sending = true
        defer { sending = false }
        do {
            update(try await api.sendSignInCode(id: id, code: code.trimmingCharacters(in: .whitespaces)))
            code = ""
        } catch {
            self.error = error.localizedDescription
        }
    }

    /// Give up: tell the machine, stop following.
    public func cancel() async {
        poller?.cancel()
        if let id = session?.id, !(session?.finished ?? true) { try? await api.cancelSignIn(id: id) }
        session?.link = nil
        session?.userCode = nil
        code = ""
    }
}
