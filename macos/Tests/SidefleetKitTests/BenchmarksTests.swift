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
        // Two on their own, and a batch of six shown as one.
        #expect(store.items.count == 8)
        #expect(store.list.count == 3)
        let first = try #require(store.items.first)
        #expect(first.entries.count == 2)
        #expect(first.baseline?.agent == .claude)
        // One judge reviewed both entries, so nothing needs a caveat.
        #expect(first.judge?.agent == .codex)
        #expect(first.judgesDiffer == false)
        #expect(first.entries.allSatisfy { $0.caveat(judge: first.judge) == nil })
        // The older benchmark had a reviewer per entry, and its candidate started elsewhere.
        let older = try #require(store.items.first { $0.id == "demo-benchmark-2" })
        #expect(older.judge == nil)
        #expect(older.judgesDiffer == true)
        #expect(older.entries[1].caveat(judge: older.judge)?.label == "Different start")

        let fresh = try await store.create(
            repo: "github.com/acme/payments",
            task: "Add rate limiting to login",
            targets: [
                ReplayTarget(agent: .claude, model: "sonnet"),
                ReplayTarget(agent: .opencode, model: "openrouter/deepseek/deepseek-v3"),
            ]
        )
        #expect(fresh.entries.count == 2)
        #expect(fresh.entries[0].isBaseline == true)
        #expect(fresh.judge?.agent == .codex)
        #expect(store.items.count == 9)

        let created = try await store.replay(
            runID: "demo-bench-base",
            targets: [ReplayTarget(agent: .opencode, model: "ollama/qwen3-coder:32b")]
        )
        #expect(created.entries.count == 2)
        #expect(created.entries[1].agent == .opencode)
        #expect(store.items.count == 10)

        let jsonl = try await store.exportJSONL(format: "trajectories", benchmarkID: created.id)
        #expect(jsonl.contains("sidefleet.trajectory.v1"))

        try await store.delete(id: created.id)
        try await store.delete(id: fresh.id)
        #expect(store.items.count == 8)
    }

    @Test("A batch adds up per model, and can be started, stopped and removed")
    @MainActor
    func batchFlow() async throws {
        let store = BenchmarksStore(api: API(backend: DemoBackend(speed: 100)))
        await store.loadList()
        await store.loadBatch(id: "demo-batch-1")
        let ranked = BatchStanding.ranked(try #require(store.batch).standings)
        #expect(ranked.map(\.outcome) == [.holdsUp, .fallsShort])
        #expect(ranked[0].answer == "Would have shipped 5 of 6 tasks. Your originals shipped 5.")
        #expect(ranked[0].costChange == "91% cheaper")
        #expect(ranked[0].timeChange == "1.8x faster")
        #expect(ranked[0].footnote == nil)
        var partly = ranked[0]
        (partly.costTasks, partly.timeTasks) = (2, 5)
        #expect(partly.footnote == "Cost covers the 2 tasks where both sides have one. Time covers the 5 tasks where both sides have one.")
        partly.costTasks = 5
        #expect(partly.footnote == "Cost and time cover the 5 tasks where both sides have them.")

        let tasks = try await store.replayable(repo: "github.com/acme/payments")
        #expect(tasks.count == 6)
        #expect(try await store.replayable(repo: "github.com/acme/docs").isEmpty)
        let started = try await store.replayBatch(runIDs: tasks.prefix(2).map(\.id), targets: [ReplayTarget(agent: .codex)])
        #expect(started.active)
        #expect(started.standings[0].answer == "0 tasks judged so far, 2 still going.")
        #expect(store.list.count == 4)
        try await store.stopBatch(id: started.id)
        #expect(store.batch?.active == false)
        #expect(store.batch?.standings[0].outcome == .tooFew)
        try await store.deleteBatch(id: started.id)
        #expect(store.batch == nil)
        #expect(store.list.count == 3)
    }

    @Test("An entry's caveat says why its verdict doesn't compare")
    func entryCaveats() throws {
        let judge = BenchmarkJudge(agent: .codex, model: "", effort: nil)
        func entry(_ fields: [String: Any]) throws -> BenchmarkEntry {
            var json: [String: Any] = [
                "run_id": "r", "is_baseline": false, "position": 1, "agent": "claude", "model": "opus",
                "status": "succeeded", "created_at": "2026-12-20T00:00:00Z", "input_tokens": 0, "output_tokens": 0,
                "cache_read_tokens": 0, "cache_write_tokens": 0, "reasoning_tokens": 0, "diff_files": 0,
                "diff_added": 0, "diff_removed": 0, "used_snapshot": true,
                "review_agent": "codex", "review_model": "", "judge_matches": true, "same_start": true,
            ]
            json.merge(fields) { $1 }
            let data = try JSONSerialization.data(withJSONObject: json)
            return try JSONDecoder().decode(BenchmarkEntry.self, from: data)
        }
        #expect(try entry([:]).caveat(judge: judge) == nil)
        #expect(try entry(["same_start": false, "judge_matches": false]).caveat(judge: judge)?.label == "Different start")
        #expect(try entry(["same_start": false, "is_baseline": true]).caveat(judge: judge) == nil)
        let other = try entry(["review_agent": "antigravity", "review_model": "gemini-4-neon-high", "judge_matches": false]).caveat(judge: judge)
        #expect(other?.label == "Other reviewer")
        #expect(other?.detail.contains("not the judge (Codex · default model)") == true)
        #expect(try entry(["judge_matches": false]).caveat(judge: nil) == nil)
        #expect(try entry(["self_judged": true]).caveat(judge: judge)?.label == "Reviewed itself")
        // Older servers send none of the new fields.
        #expect(try entry(["judge_matches": NSNull(), "same_start": NSNull()]).caveat(judge: judge) == nil)
    }
}
