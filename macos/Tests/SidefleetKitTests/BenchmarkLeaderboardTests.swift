import Testing
@testable import SidefleetKit

@Suite("Benchmark leaderboard")
struct BenchmarkLeaderboardTests {
    @Test("Shared baselines count once and missing metrics do not dilute averages")
    @MainActor
    func reviewedRuns() async throws {
        let api = API(backend: DemoBackend(speed: 100))
        let items = try await api.benchmarks()
        var bench = try #require(items.first)
        let base = try #require(bench.baseline)
        var fix = base
        fix.runId = "fix"
        fix.verdict?.verdict = "fix"
        fix.costUsd = 0
        fix.durationMs = nil
        var restart = base
        restart.runId = "restart"
        restart.verdict?.verdict = "start_over"
        restart.costUsd = nil
        restart.durationMs = 60_000
        bench.entries = [base, fix, restart]
        let rows = BenchmarkStanding.leaderboard([bench, bench])
        let row = try #require(rows.first)
        #expect(rows.count == 1)
        #expect(row.reviewed == 3)
        #expect(row.shipped == 1)
        #expect(row.durationMs == 90_000)
        #expect(row.cost == 0.21)
    }

    @Test("Separate efforts and exclude pending, missing and failed reviews")
    @MainActor
    func groups() async throws {
        let api = API(backend: DemoBackend(speed: 100))
        let items = try await api.benchmarks()
        var bench = try #require(items.first)
        let base = try #require(bench.baseline)
        var high = base
        high.runId = "high"
        high.effort = "high"
        high.verdict?.verdict = "fix"
        var pending = base
        pending.runId = "pending"
        pending.reviewStatus = .running
        var failed = base
        failed.runId = "failed"
        failed.reviewStatus = .failed
        var missing = base
        missing.runId = "missing"
        missing.verdict = nil
        bench.entries = [high, base, pending, failed, missing]
        let rows = BenchmarkStanding.leaderboard([bench])
        #expect(rows.map(\.rate) == [1, 0])
        #expect(rows.map(\.reviewed) == [1, 1])
    }
}
