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
        #expect(store.items.count == 2)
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
        #expect(store.items.count == 3)

        let created = try await store.replay(
            runID: "demo-bench-base",
            targets: [ReplayTarget(agent: .opencode, model: "ollama/qwen3-coder:32b")]
        )
        #expect(created.entries.count == 2)
        #expect(created.entries[1].agent == .opencode)
        #expect(store.items.count == 4)

        let jsonl = try await store.exportJSONL(format: "trajectories", benchmarkID: created.id)
        #expect(jsonl.contains("sidefleet.trajectory.v1"))

        try await store.delete(id: created.id)
        try await store.delete(id: fresh.id)
        #expect(store.items.count == 2)

        // Budgeted benchmark creation, confirm, recheck, and cancel flow.
        let budgeted = try await store.create(
            repo: "github.com/acme/payments",
            task: "Budgeted comparison",
            targets: [
                ReplayTarget(agent: .opencode, model: "openrouter/anthropic/claude-sonnet-4.5"),
                ReplayTarget(agent: .opencode, model: "openrouter/openai/gpt-4o"),
            ],
            workerID: "demo-mac",
            budgetCapUsd: 10.0
        )
        let budget = try #require(budgeted.budget)
        #expect(budget.status == .awaitingConfirmation)
        #expect(budget.capMicros == 10_000_000)
        try await store.confirmBudget(id: budget.id, benchmarkID: budgeted.id)
        #expect(store.selected?.budget?.status == .ready)
        try await store.cancelBudget(id: budget.id, benchmarkID: budgeted.id)
        #expect(store.selected?.budget?.status == .cancelled)
        try await store.delete(id: budgeted.id)
        #expect(store.items.count == 2)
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
