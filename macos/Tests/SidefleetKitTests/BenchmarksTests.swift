import Foundation
import Testing
@testable import SidefleetKit

@Suite("Benchmarks")
struct BenchmarksTests {
    @Test("Demo backend lists, replays, exports, and deletes benchmarks")
    @MainActor
    func demoBenchmarksFlow() async throws {
        let backend = DemoBackend(speed: 100)
        let api = API(backend: backend)
        let store = BenchmarksStore(api: api)

        await store.loadList()
        #expect(store.items.count == 1)
        let first = try #require(store.items.first)
        #expect(first.entries.count == 2)
        #expect(first.baseline?.agent == .claude)

        let created = try await store.replay(
            runID: "demo-bench-base",
            targets: [ReplayTarget(agent: .opencode, model: "ollama/qwen3-coder:32b")]
        )
        #expect(created.entries.count == 2)
        #expect(created.entries[1].agent == .opencode)
        #expect(store.items.count == 2)

        let jsonl = try await store.exportJSONL(format: "trajectories", benchmarkID: created.id)
        #expect(jsonl.contains("sidefleet.trajectory.v1"))

        try await store.delete(id: created.id)
        #expect(store.items.count == 1)
    }
}
