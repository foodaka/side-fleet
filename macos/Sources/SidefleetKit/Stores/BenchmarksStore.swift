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
    public private(set) var loading = false
    public private(set) var error: String?
    @ObservationIgnored private var requestSeq = 0

    public init(api: API) {
        self.api = api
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

    public func create(
        repo: String,
        task: String,
        targets: [ReplayTarget],
        reviewer: JSONValue = .string("auto"),
        permissionMode: String? = nil,
        workerID: String? = nil,
        budgetCapUsd: Double? = nil
    ) async throws -> BenchmarkDetail {
        let created = try await api.createBenchmark(
            repo: repo,
            task: task,
            targets: targets,
            reviewer: reviewer,
            permissionMode: permissionMode,
            workerID: workerID,
            budgetCapUsd: budgetCapUsd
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

    public func confirmBudget(id: String, benchmarkID: String) async throws {
        _ = try await api.confirmBudget(id: id)
        await loadDetail(id: benchmarkID)
    }

    public func cancelBudget(id: String, benchmarkID: String) async throws {
        _ = try await api.cancelBudget(id: id)
        await loadDetail(id: benchmarkID)
    }

    public func recheckBudget(id: String, benchmarkID: String) async throws {
        _ = try await api.recheckBudget(id: id)
        await loadDetail(id: benchmarkID)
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
