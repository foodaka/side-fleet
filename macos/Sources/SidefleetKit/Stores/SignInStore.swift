import Foundation
import Observation

// Signing an agent in on a machine from the app: its worker runs the agent's own sign-in and
// relays the link (and, when the CLI asks, the code). A port of the page's sign-in dialog.

extension API {
    /// Ask machine `worker` to sign `agent` in. Only the machine's owner may.
    public func startSignIn(worker: String, agent: AgentID) async throws -> SignInSession {
        try await post("/v1/workers/\(Self.pathPart(worker))/sign-in", ["agent": .string(agent.rawValue)])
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
    @ObservationIgnored private var poller: Task<Void, Never>?
    @ObservationIgnored private var opened = false
    /// Polls in a row that may fail to connect before giving up.
    static let maxMisses = 30

    public init(target: SignInTarget, api: API, pollEvery: Duration = .seconds(1), openLink: @escaping @MainActor (URL) -> Void) {
        self.target = target
        self.api = api
        self.pollEvery = pollEvery
        self.openLink = openLink
    }

    /// `asking` until the control plane answers, then the session's state.
    public var state: String { error != nil ? "failed" : (session?.state ?? "asking") }
    public var finished: Bool { error != nil || (session?.finished ?? false) }
    public var link: URL? { session?.link.flatMap(URL.init(string:)) }
    public var canSend: Bool { state == "needs_code" && !code.trimmingCharacters(in: .whitespaces).isEmpty && !sending }

    /// What the sheet says now.
    public var headline: String {
        let name = Format.agentName(target.agent)
        switch state {
        case "asking", "waiting", "starting": return "Asking \(target.machine) to start \(name)’s sign-in…"
        case "link": return "Finish signing in on the page that opened."
        case "needs_code": return "Paste the code the sign-in page shows."
        case "working": return "Signing in…"
        case "done": return SignInRules.done(target, resumed: session?.resumed ?? 0)
        default: return error ?? session?.message ?? "The sign-in didn’t finish."
        }
    }

    /// Ask the machine, then follow along until it ends.
    public func start() {
        poller?.cancel()
        error = nil
        session = nil
        code = ""
        opened = false
        poller = Task { [weak self] in await self?.run() }
    }

    private func run() async {
        do {
            var s = try await api.startSignIn(worker: target.workerID, agent: target.agent)
            update(s)
            var misses = 0
            while !s.finished, !Task.isCancelled {
                try await Task.sleep(for: pollEvery)
                do {
                    s = try await api.signIn(id: s.id)
                    misses = 0
                } catch APIError.transport(let why) {
                    // A phone cuts the connection when you go to the sign-in page: the machine is still waiting.
                    misses += 1
                    if misses >= Self.maxMisses { throw APIError.transport(why) }
                    continue
                }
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
