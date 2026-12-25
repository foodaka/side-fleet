import Foundation

/// Demo backend support for `/v1/runs/:id/replay`, `/v1/benchmarks`, `/v1/benchmarks/:id`,
/// and `/v1/export/trajectories`.
struct DemoBenchmarks: Sendable {
    private var items: [JSONValue]

    init(now: Date = Date()) {
        let iso: (Date) -> String = { ISO8601DateFormatter().string(from: $0) }
        let baseline: JSONValue = [
            "run_id": "demo-bench-base",
            "is_baseline": true,
            "position": 0,
            "agent": "claude",
            "model": "claude-sonnet-4-6",
            "status": "succeeded",
            "created_at": .string(iso(now.addingTimeInterval(-3600))),
            "started_at": .string(iso(now.addingTimeInterval(-3590))),
            "finished_at": .string(iso(now.addingTimeInterval(-3470))),
            "duration_ms": 120_000,
            "review_run_id": "demo-bench-base-rv",
            "review_status": "succeeded",
            "review_agent": "codex",
            "review_model": "gpt-5.3-codex",
            "verdict": [
                "verdict": "ship",
                "summary": "Retry backoff and unit tests pass cleanly.",
                "reasons": [],
                "checks": [["name": "cargo test", "ok": true]],
            ],
            "input_tokens": 42_000,
            "output_tokens": 3_200,
            "cache_read_tokens": 18_000,
            "cache_write_tokens": 0,
            "reasoning_tokens": 0,
            "cost_usd": 0.42,
            "diff_files": 2,
            "diff_added": 38,
            "diff_removed": 9,
            "used_snapshot": true,
            "judge_matches": true,
            "self_judged": false,
            "same_start": true,
        ]
        let candidate: JSONValue = [
            "run_id": "demo-bench-qwen",
            "is_baseline": false,
            "position": 1,
            "agent": "opencode",
            "model": "openrouter/deepseek/deepseek-v3",
            "status": "succeeded",
            "created_at": .string(iso(now.addingTimeInterval(-3400))),
            "started_at": .string(iso(now.addingTimeInterval(-3390))),
            "finished_at": .string(iso(now.addingTimeInterval(-3300))),
            "duration_ms": 90_000,
            "review_run_id": "demo-bench-qwen-rv",
            "review_status": "succeeded",
            "review_agent": "codex",
            "review_model": "gpt-5.3-codex",
            "verdict": [
                "verdict": "ship",
                "summary": "Equivalent backoff implementation, all tests pass.",
                "reasons": [],
                "checks": [["name": "cargo test", "ok": true]],
            ],
            "input_tokens": 40_000,
            "output_tokens": 2_800,
            "cache_read_tokens": 0,
            "cache_write_tokens": 0,
            "reasoning_tokens": 0,
            "cost_usd": 0.04,
            "diff_files": 2,
            "diff_added": 34,
            "diff_removed": 9,
            "used_snapshot": true,
            "judge_matches": true,
            "self_judged": false,
            "same_start": true,
        ]
        // An older benchmark, from before every entry had the same judge: Codex reviewed one
        // entry and Claude Code the other, and the candidate started from a newer HEAD.
        let olderBaseline: JSONValue = [
            "run_id": "demo-bench-cache-base",
            "is_baseline": true,
            "position": 0,
            "agent": "claude",
            "model": "opus",
            "effort": "high",
            "status": "succeeded",
            "created_at": .string(iso(now.addingTimeInterval(-86_400))),
            "started_at": .string(iso(now.addingTimeInterval(-86_390))),
            "finished_at": .string(iso(now.addingTimeInterval(-86_340))),
            "duration_ms": 49_000,
            "review_run_id": "demo-bench-cache-base-rv",
            "review_status": "succeeded",
            "review_agent": "codex",
            "review_model": "gpt-5.3-codex",
            "verdict": [
                "verdict": "fix",
                "summary": "The cache never expires, so a price change needs a restart.",
                "reasons": ["Expire cached prices after an hour"],
                "checks": [["name": "cargo test", "ok": true]],
            ],
            "input_tokens": 380_000,
            "output_tokens": 76_000,
            "cache_read_tokens": 0,
            "cache_write_tokens": 0,
            "reasoning_tokens": 0,
            "cost_usd": 0.69,
            "diff_files": 3,
            "diff_added": 52,
            "diff_removed": 11,
            "used_snapshot": true,
            "self_judged": false,
            "same_start": true,
        ]
        let olderCandidate: JSONValue = [
            "run_id": "demo-bench-cache-gemini",
            "is_baseline": false,
            "position": 1,
            "agent": "antigravity",
            "model": "gemini-4-neon-high",
            "status": "succeeded",
            "created_at": .string(iso(now.addingTimeInterval(-86_000))),
            "started_at": .string(iso(now.addingTimeInterval(-85_990))),
            "finished_at": .string(iso(now.addingTimeInterval(-85_874))),
            "duration_ms": 116_000,
            "review_run_id": "demo-bench-cache-gemini-rv",
            "review_status": "succeeded",
            "review_agent": "claude",
            "review_model": "sonnet",
            "verdict": [
                "verdict": "ship",
                "summary": "Caches prices with a one-hour expiry and tests the expiry.",
                "reasons": [],
                "checks": [["name": "cargo test", "ok": true]],
            ],
            "input_tokens": 790_000,
            "output_tokens": 76_000,
            "cache_read_tokens": 0,
            "cache_write_tokens": 0,
            "reasoning_tokens": 0,
            "cost_usd": 0.55,
            "diff_files": 3,
            "diff_added": 61,
            "diff_removed": 11,
            "used_snapshot": false,
            "self_judged": false,
            "same_start": false,
        ]
        items = [
            [
                "id": "demo-benchmark-1",
                "source_run_id": "demo-bench-base",
                "repo": "github.com/acme/payments",
                "task": "Add exponential backoff with jitter to webhook retries",
                "title": "Webhook retry backoff",
                "reviewer": ["agent": "codex", "model": "gpt-5.3-codex", "effort": .null],
                "judge": ["agent": "codex", "model": "gpt-5.3-codex"],
                "judges_differ": false,
                "created_at": .string(iso(now.addingTimeInterval(-3400))),
                "entries": [baseline, candidate],
            ],
            [
                "id": "demo-benchmark-2",
                "source_run_id": "demo-bench-cache-base",
                "repo": "github.com/acme/payments",
                "task": "Cache the pricing table lookups",
                "title": "Pricing cache",
                "reviewer": ["agent": .null],
                "judges_differ": true,
                "created_at": .string(iso(now.addingTimeInterval(-86_000))),
                "entries": [olderBaseline, olderCandidate],
            ],
        ]
    }

    mutating func handle(_ method: String, _ seg: [String], query: String, body: JSONValue?, now: Date) throws -> Data? {
        let encode: (JSONValue) throws -> Data = { try JSONEncoder().encode($0) }
        let iso: (Date) -> String = { ISO8601DateFormatter().string(from: $0) }

        if method == "GET", seg == ["v1", "benchmarks"] {
            return try encode(.array(items))
        }
        if method == "POST", seg == ["v1", "benchmarks"] {
            let repo = body?["repo"]?.string ?? "github.com/acme/payments"
            let task = body?["task"]?.string ?? ""
            let targets = body?["targets"]?.array ?? []
            guard !task.isEmpty else {
                throw APIError.status(400, "task must not be empty")
            }
            guard targets.count >= 2 else {
                throw APIError.status(400, "pick at least 2 models to compare on a new task")
            }
            var entries: [JSONValue] = []
            var sourceID = ""
            for (idx, t) in targets.enumerated() {
                let rid = UUID().uuidString.lowercased()
                if idx == 0 { sourceID = rid }
                entries.append([
                    "run_id": .string(rid),
                    "is_baseline": .bool(idx == 0),
                    "position": .number(Double(idx)),
                    "agent": .string(t["agent"]?.string ?? "claude"),
                    "model": .string(t["model"]?.string ?? ""),
                    "status": "queued",
                    "created_at": .string(iso(now)),
                    "input_tokens": 0,
                    "output_tokens": 0,
                    "cache_read_tokens": 0,
                    "cache_write_tokens": 0,
                    "reasoning_tokens": 0,
                    "diff_files": 0,
                    "diff_added": 0,
                    "diff_removed": 0,
                    "used_snapshot": .bool(idx == 0),
                ])
            }
            let benchID = UUID().uuidString.lowercased()
            var createdObj: [String: JSONValue] = [
                "id": .string(benchID),
                "source_run_id": .string(sourceID),
                "repo": .string(repo),
                "task": .string(task),
                "reviewer": body?["reviewer"] ?? .string("auto"),
                "judge": ["agent": "codex", "model": ""],
                "created_at": .string(iso(now)),
                "entries": .array(entries),
            ]
            if let capUsd = body?["budget"]?["cap_usd"]?.double {
                let capMicros = Int64((capUsd * 1_000_000.0).rounded())
                let perEntry = targets.isEmpty ? capMicros : capMicros / Int64(targets.count)
                let workerID = body?["worker_id"]?.string ?? "demo-mac"
                createdObj["budget"] = [
                    "id": .string(UUID().uuidString.lowercased()),
                    "worker_id": .string(workerID),
                    "benchmark_id": .string(benchID),
                    "funding_mode": "existing_balance",
                    "cap_micros": .number(Double(capMicros)),
                    "entry_cap_micros": .number(Double(perEntry)),
                    "entry_slots_total": .number(Double(targets.count)),
                    "judge_cap_micros": 0,
                    "judge_slots_total": 0,
                    "judge_slots_used": 0,
                    "spent_micros": 0,
                    "openrouter_balance_micros": 25_000_000,
                    "status": "awaiting_confirmation",
                ]
            }
            let created: JSONValue = .object(createdObj)
            items.insert(created, at: 0)
            return try encode(created)
        }
        if method == "GET", seg.count == 3, seg[0] == "v1", seg[1] == "benchmarks" {
            guard let found = items.first(where: { $0["id"]?.string == seg[2] }) else {
                throw APIError.status(404, "benchmark not found")
            }
            return try encode(found)
        }
        if method == "DELETE", seg.count == 3, seg[0] == "v1", seg[1] == "benchmarks" {
            guard let idx = items.firstIndex(where: { $0["id"]?.string == seg[2] }) else {
                throw APIError.status(404, "benchmark not found")
            }
            items.remove(at: idx)
            return Data()
        }
        if method == "POST", seg.count == 4, seg[0] == "v1", seg[1] == "budgets",
           ["confirm", "cancel", "recheck"].contains(seg[3]) {
            let budgetID = seg[2]
            let action = seg[3]
            guard let idx = items.firstIndex(where: { $0["budget"]?["id"]?.string == budgetID }),
                  case .object(var benchObj) = items[idx],
                  case .object(var budgetObj) = benchObj["budget"] else {
                throw APIError.status(404, "budget not found")
            }
            switch action {
            case "confirm": budgetObj["status"] = "ready"
            case "cancel": budgetObj["status"] = "cancelled"
            case "recheck": budgetObj["status"] = "awaiting_confirmation"
            default: break
            }
            benchObj["budget"] = .object(budgetObj)
            items[idx] = .object(benchObj)
            return try encode(.object(budgetObj))
        }
        if method == "POST", seg.count == 4, seg[0] == "v1", seg[1] == "runs", seg[3] == "replay" {
            let sourceID = seg[2]
            let targets = body?["targets"]?.array ?? []
            guard !targets.isEmpty else {
                throw APIError.status(400, "pick at least one model to compare")
            }
            var entries: [JSONValue] = [
                [
                    "run_id": .string(sourceID),
                    "is_baseline": true,
                    "position": 0,
                    "agent": "claude",
                    "model": "sonnet",
                    "status": "succeeded",
                    "created_at": .string(iso(now.addingTimeInterval(-600))),
                    "duration_ms": 90_000,
                    "input_tokens": 12_000,
                    "output_tokens": 1_200,
                    "cache_read_tokens": 0,
                    "cache_write_tokens": 0,
                    "reasoning_tokens": 0,
                    "cost_usd": 0.12,
                    "diff_files": 1,
                    "diff_added": 15,
                    "diff_removed": 4,
                    "used_snapshot": true,
                ]
            ]
            for (idx, t) in targets.enumerated() {
                entries.append([
                    "run_id": .string(UUID().uuidString.lowercased()),
                    "is_baseline": false,
                    "position": .number(Double(idx + 1)),
                    "agent": .string(t["agent"]?.string ?? "opencode"),
                    "model": .string(t["model"]?.string ?? ""),
                    "status": "queued",
                    "created_at": .string(iso(now)),
                    "input_tokens": 0,
                    "output_tokens": 0,
                    "cache_read_tokens": 0,
                    "cache_write_tokens": 0,
                    "reasoning_tokens": 0,
                    "diff_files": 0,
                    "diff_added": 0,
                    "diff_removed": 0,
                    "used_snapshot": true,
                ])
            }
            let created: JSONValue = [
                "id": .string(UUID().uuidString.lowercased()),
                "source_run_id": .string(sourceID),
                "repo": "github.com/acme/payments",
                "task": "Replayed task",
                "title": "Model comparison",
                "reviewer": body?["reviewer"] ?? .string("auto"),
                "judge": ["agent": "codex", "model": ""],
                "created_at": .string(iso(now)),
                "entries": .array(entries),
            ]
            items.insert(created, at: 0)
            return try encode(created)
        }
        if method == "GET", seg == ["v1", "export", "trajectories"] {
            let line = "{\"schema\":\"sidefleet.trajectory.v1\",\"run_id\":\"demo-bench-base\",\"repo\":\"github.com/acme/payments\"}\n"
            return Data(line.utf8)
        }
        return nil
    }
}
