import Foundation
import Observation

@MainActor
@Observable
public final class BenchmarksStore {
    private let api: API
    public private(set) var repos: [String] = []
    public var repoFilter: String = "" {
        didSet {
            if oldValue != repoFilter { items = [] }
        }
    }
    public private(set) var items: [BenchmarkDetail] = []
    public private(set) var selected: BenchmarkDetail?
    public private(set) var batch: BenchmarkBatch?
    public private(set) var loading = false
    public private(set) var error: String?
    public private(set) var batchError: String?
    @ObservationIgnored private var requestSeq = 0
    @ObservationIgnored private var batchSeq = 0

    public init(api: API) {
        self.api = api
    }

    /// Forget everything: another organization's benchmarks are next.
    public func reset() {
        requestSeq += 1
        batchSeq += 1
        repoFilter = ""
        (repos, items, selected, batch, error, batchError) = ([], [], nil, nil, nil, nil)
        loading = false
    }

    public func loadList() async {
        requestSeq += 1
        let seq = requestSeq
        loading = true
        defer { if seq == requestSeq { loading = false } }
        do {
            let list = try await api.benchmarks(repo: repoFilter.isEmpty ? nil : repoFilter)
            guard seq == requestSeq else { return }
            if repoFilter.isEmpty { repos = Set(list.map(\.repo)).sorted() }
            items = list
            error = nil
        } catch {
            guard seq == requestSeq else { return }
            self.error = error.localizedDescription
        }
    }

    public func loadDetail(id: String) async {
        loading = true
        defer { loading = false }
        do {
            selected = try await api.benchmark(id: id)
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
    }

    /// The list with each batch as one item.
    public var list: [BenchmarkListItem] { BenchmarkListItem.group(items) }

    public func loadBatch(id: String) async {
        batchSeq += 1
        let seq = batchSeq
        if batch?.id != id { (batch, batchError) = (nil, nil) }
        do {
            let loaded = try await api.benchmarkBatch(id: id)
            // Another replay was opened, or this one was stopped, while it loaded.
            guard seq == batchSeq else { return }
            (batch, batchError) = (loaded, nil)
        } catch {
            guard seq == batchSeq else { return }
            batchError = error.localizedDescription
        }
    }

    public func replayable(repo: String) async throws -> [ReplayableTask] {
        try await api.replayableTasks(repo: repo)
    }

    public func replayBatch(runIDs: [String], targets: [ReplayTarget]) async throws -> BenchmarkBatch {
        let created = try await api.createBatch(runIDs: runIDs, targets: targets)
        batchSeq += 1
        (batch, batchError) = (created, nil)
        items.insert(contentsOf: created.benchmarks, at: 0)
        return created
    }

    public func stopBatch(id: String) async throws {
        let stopped = try await api.stopBatch(id: id)
        batchSeq += 1
        (batch, batchError) = (stopped, nil)
    }

    public func deleteBatch(id: String) async throws {
        try await api.deleteBatch(id: id)
        items.removeAll { $0.batchId == id }
        batchSeq += 1
        if batch?.id == id { batch = nil }
    }

    public func create(
        repo: String,
        task: String,
        targets: [ReplayTarget],
        reviewer: JSONValue = .string("auto"),
        permissionMode: String? = nil
    ) async throws -> BenchmarkDetail {
        let created = try await api.createBenchmark(
            repo: repo,
            task: task,
            targets: targets,
            reviewer: reviewer,
            permissionMode: permissionMode
        )
        selected = created
        items.insert(created, at: 0)
        return created
    }

    public func replay(
        runID: String,
        targets: [ReplayTarget],
        reviewer: JSONValue = .string("auto")
    ) async throws -> BenchmarkDetail {
        let created = try await api.replayRun(runID: runID, targets: targets, reviewer: reviewer)
        selected = created
        items.insert(created, at: 0)
        return created
    }

    public func delete(id: String) async throws {
        try await api.deleteBenchmark(id: id)
        items.removeAll { $0.id == id }
        if selected?.id == id { selected = nil }
    }

    public func exportJSONL(format: String = "trajectories", benchmarkID: String? = nil) async throws -> String {
        try await api.exportTrajectories(
            format: format,
            benchmarkID: benchmarkID,
            repo: repoFilter.isEmpty ? nil : repoFilter
        )
    }
}
