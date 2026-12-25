import Foundation

/// Keeps the last answer to the few requests a first screen needs, on disk, so the phone app opens to
/// your tasks rather than to a spinner, and still shows them with no signal. Everything goes through
/// to the backend it wraps.
public final class SnapshotBackend: Backend, @unchecked Sendable {
    static let me = "/v1/me", workers = "/v1/workers", runs = "/v1/runs?limit=100"
    /// Who is in the org: without them a teammate's task would look like yours.
    static func members(_ org: String) -> String { "/v1/orgs/\(org)/members" }
    private static func keeps(_ path: String) -> Bool {
        [me, workers, runs].contains(path) || (path.hasPrefix("/v1/orgs/") && path.hasSuffix("/members"))
    }

    private let inner: Backend
    private let folder: URL
    private let lock = NSLock()
    private var org = ""
    /// What each file holds, so an unchanged answer isn't written again on every poll.
    private var written: [String: Data] = [:]

    public init(_ inner: Backend, folder: URL) {
        self.inner = inner
        self.folder = folder
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }

    public func setOrg(_ id: String) {
        lock.withLock { org = id }
        inner.setOrg(id)
    }

    public func send(_ method: String, _ path: String, body: JSONValue?) async throws -> Data {
        // Read before asking: an answer for the org you just left must not be kept as the new one's.
        let org = lock.withLock { self.org }
        let data = try await inner.send(method, path, body: body)
        if method == "GET", Self.keeps(path) { keep(data, path, org) }
        return data
    }

    public func send(_ method: String, _ path: String, body: JSONValue?, inOrg org: String?) async throws -> Data {
        try await inner.send(method, path, body: body, inOrg: org)
    }

    public func stream(_ path: String, lastEventID: Int?) -> AsyncThrowingStream<SSEFrame, Error> {
        inner.stream(path, lastEventID: lastEventID)
    }

    private func file(_ path: String, _ org: String) -> URL {
        let name = (org.isEmpty ? "first" : org) + path
        return folder.appendingPathComponent(String(name.map { $0.isASCII && ($0.isLetter || $0.isNumber) ? $0 : "-" }) + ".json")
    }

    private func keep(_ data: Data, _ path: String, _ org: String) {
        let url = file(path, org)
        let changed = lock.withLock {
            guard written[url.path] != data else { return false }
            written[url.path] = data
            return true
        }
        guard changed else { return }
        #if os(iOS)
        // Task titles: unreadable until the phone has been unlocked once since it started.
        try? data.write(to: url, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        #else
        try? data.write(to: url, options: .atomic)
        #endif
    }

    /// The last answer kept for the current org, if it still reads.
    func saved<T: Decodable>(_ path: String, as: T.Type = T.self) -> T? {
        let url = file(path, lock.withLock { org })
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try? API.decode(data)
    }

    /// Signing out: nothing of the last person's stays behind.
    public func clear() {
        lock.withLock { written = [:] }
        try? FileManager.default.removeItem(at: folder)
    }
}

extension FleetStore {
    /// Show what the last launch saw until the first refresh lands. `conn` stays `connecting`, so the
    /// app can say the list may be old.
    public func prime(from saved: SnapshotBackend) {
        guard !loaded, let me: Me = saved.saved(SnapshotBackend.me), let workers: [Worker] = saved.saved(SnapshotBackend.workers),
              let runs: [RunSummary] = saved.saved(SnapshotBackend.runs) else { return }
        let org = me.orgs.first { $0.id == orgID } ?? me.orgs.first
        show(me: me, workers: workers, runs: runs, members: org.flatMap { saved.saved(SnapshotBackend.members($0.id)) } ?? [])
    }
}
