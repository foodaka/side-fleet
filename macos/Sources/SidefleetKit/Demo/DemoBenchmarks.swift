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
        // Six past tasks replayed on two models: DeepSeek ships as many as the originals, Haiku doesn't.
        let tasks: [(title: String, original: String, deepseek: String, haiku: String)] = [
            ("Fix the refund rounding error", "ship", "ship", "ship"),
            ("Validate webhook signatures", "ship", "ship", "fix"),
            ("Paginate the payouts endpoint", "ship", "ship", "ship"),
            ("Retry failed card captures", "fix", "ship", "start_over"),
            ("Add an index for payout lookups", "ship", "fix", "ship"),
            ("Log the idempotency key on charges", "ship", "ship", "fix"),
        ]
        let started = iso(now.addingTimeInterval(-172_800))
        items += tasks.enumerated().map { i, t in
            let entry: (Int, String, String, String, Double) -> JSONValue = { position, agent, model, verdict, cost in
                [
                    "run_id": .string("demo-batch-\(i)-\(position)"),
                    "is_baseline": .bool(position == 0),
                    "position": .number(Double(position)),
                    "agent": .string(agent),
                    "model": .string(model),
                    "status": "succeeded",
                    "created_at": .string(started),
                    "duration_ms": .number(position == 0 ? 180_000 : 100_000),
                    "review_run_id": .string("demo-batch-\(i)-\(position)-rv"),
                    "review_status": "succeeded",
                    "review_agent": "codex",
                    "review_model": "gpt-5.3-codex",
                    "verdict": ["verdict": .string(verdict), "summary": "", "reasons": [], "checks": []],
                    "input_tokens": 30_000, "output_tokens": 3_000, "cache_read_tokens": 0,
                    "cache_write_tokens": 0, "reasoning_tokens": 0,
                    "cost_usd": .number(cost),
                    "diff_files": 2, "diff_added": 24, "diff_removed": 6,
                    "used_snapshot": true, "review_blind": true, "judge_matches": true, "self_judged": false, "same_start": true,
                ]
            }
            return [
                "id": .string("demo-batch-bench-\(i)"),
                "source_run_id": .string("demo-batch-\(i)-0"),
                "repo": "github.com/acme/payments",
                "task": .string(t.title),
                "title": .string(t.title),
                "judge": ["agent": "codex", "model": "gpt-5.3-codex"],
                "judges_differ": false,
                "batch_id": "demo-batch-1",
                "batch_size": .number(Double(tasks.count)),
                "created_at": .string(started),
                "entries": [
                    entry(0, "claude", "opus", t.original, 0.90),
                    entry(1, "opencode", "openrouter/deepseek/deepseek-v3", t.deepseek, 0.08),
                    entry(2, "claude", "haiku", t.haiku, 0.12),
                ],
            ]
        }
    }

    /// The batch as the server adds it up, for the demo's simple cases: an entry is judged or still going.
    private func batch(_ id: String) -> JSONValue? {
        let members = items.filter { $0["batch_id"]?.string == id }
        guard let first = members.first, let candidates = first["entries"]?.array?.dropFirst() else { return nil }
        var active = false
        let standings: [JSONValue] = candidates.enumerated().map { offset, c in
            var shipped = 0, judged = 0, original = 0, pending = 0
            var cost = 0.0, originalCost = 0.0
            for m in members {
                guard let entries = m["entries"]?.array, entries.count > offset + 1 else { continue }
                guard let verdict = entries[offset + 1]["verdict"]?["verdict"]?.string else {
                    if entries[offset + 1]["status"]?.string == "queued" { pending += 1 }
                    continue
                }
                judged += 1
                if verdict == "ship" { shipped += 1 }
                if entries[0]["verdict"]?["verdict"]?.string == "ship" { original += 1 }
                cost += entries[offset + 1]["cost_usd"]?.double ?? 0
                originalCost += entries[0]["cost_usd"]?.double ?? 0
            }
            active = active || pending > 0
            let outcome = pending > 0 ? "running" : judged < 5 ? "too_few" : shipped >= original && shipped * 2 >= judged ? "holds_up" : "falls_short"
            let n: (Int) -> JSONValue = { .number(Double($0)) }
            return [
                "agent": c["agent"] ?? "claude", "model": c["model"] ?? "",
                "shipped": n(shipped), "judged": n(judged), "failed": 0, "pending": n(pending),
                "left_out": n(members.count - judged - pending),
                "paired": n(judged), "paired_shipped": n(shipped), "original_shipped": n(original),
                "cost_tasks": n(judged), "cost_usd": .number(cost), "original_cost_usd": .number(originalCost),
                "time_tasks": n(judged), "duration_ms": n(judged * 100_000), "original_duration_ms": n(judged * 180_000),
                "self_judged": false, "original_self_judged": false, "outcome": .string(outcome),
            ]
        }
        return [
            "id": .string(id), "repos": [first["repo"] ?? ""], "created_at": first["created_at"] ?? "",
            "judge": first["judge"] ?? .null, "active": .bool(active),
            "standings": .array(standings), "benchmarks": .array(members),
        ]
    }

    /// Past tasks the demo offers to replay: the ones its finished batch used.
    private func replayable(now: Date) -> [JSONValue] {
        (0..<6).compactMap { i in
            guard let b = items.first(where: { $0["id"]?.string == "demo-batch-bench-\(i)" }) else { return nil }
            return [
                "id": .string("demo-batch-\(i)-0"), "title": b["title"] ?? "", "repo": b["repo"] ?? "",
                "agent": "claude", "model": "opus",
                "created_at": .string(ISO8601DateFormatter().string(from: now.addingTimeInterval(Double(-86_400 * (i + 3))))),
                "worker_id": "mac-studio", "machine": "Mac Studio",
                "agents": ["claude", "codex", "opencode"],
            ]
        }
    }

    private mutating func startBatch(body: JSONValue?, now: Date) throws -> JSONValue {
        let ids = (body?["run_ids"]?.array ?? []).compactMap(\.string)
        let targets = body?["targets"]?.array ?? []
        guard !ids.isEmpty, !targets.isEmpty else { throw APIError.status(400, "pick 1 to 10 tasks to replay") }
        let batchID = UUID().uuidString.lowercased()
        let created = ISO8601DateFormatter().string(from: now)
        let started: [JSONValue] = ids.compactMap { id in
            guard let source = items.first(where: { $0["source_run_id"]?.string == id }),
                  let original = source["entries"]?.array?.first else { return nil }
            let replays: [JSONValue] = targets.enumerated().map { i, t in
                [
                    "run_id": .string(UUID().uuidString.lowercased()),
                    "is_baseline": false, "position": .number(Double(i + 1)),
                    "agent": t["agent"] ?? "opencode", "model": t["model"] ?? "",
                    "status": "queued", "created_at": .string(created),
                    "input_tokens": 0, "output_tokens": 0, "cache_read_tokens": 0, "cache_write_tokens": 0, "reasoning_tokens": 0,
                    "diff_files": 0, "diff_added": 0, "diff_removed": 0, "used_snapshot": true,
                ]
            }
            return [
                "id": .string(UUID().uuidString.lowercased()), "source_run_id": .string(id),
                "repo": source["repo"] ?? "", "task": source["task"] ?? "", "title": source["title"] ?? "",
                "judge": ["agent": "codex", "model": "gpt-5.3-codex"],
                "batch_id": .string(batchID), "batch_size": .number(Double(ids.count)),
                "created_at": .string(created), "entries": .array([original] + replays),
            ]
        }
        items.insert(contentsOf: started, at: 0)
        guard let out = batch(batchID) else { throw APIError.status(400, "these tasks can't be replayed fairly") }
        return out
    }

    /// End a batch's queued replays, as Stop all does.
    private mutating func stopBatch(_ id: String) {
        for i in items.indices where items[i]["batch_id"]?.string == id {
            guard case .object(var b) = items[i], let entries = b["entries"]?.array else { continue }
            b["entries"] = .array(entries.map { e in
                guard case .object(var o) = e, o["status"]?.string == "queued" else { return e }
                o["status"] = "stopped"
                return .object(o)
            })
            items[i] = .object(b)
        }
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
            let created: JSONValue = [
                "id": .string(UUID().uuidString.lowercased()),
                "source_run_id": .string(sourceID),
                "repo": .string(repo),
                "task": .string(task),
                "reviewer": body?["reviewer"] ?? .string("auto"),
                "judge": ["agent": "codex", "model": ""],
                "created_at": .string(iso(now)),
                "entries": .array(entries),
            ]
            items.insert(created, at: 0)
            return try encode(created)
        }
        if method == "GET", seg == ["v1", "benchmarks", "replayable"] {
            let repo = URLComponents(string: "?\(query)")?.queryItems?.first { $0.name == "repo" }?.value
            return try encode(.array(replayable(now: now).filter { repo == nil || $0["repo"]?.string == repo }))
        }
        if method == "POST", seg == ["v1", "benchmarks", "batches"] {
            return try encode(try startBatch(body: body, now: now))
        }
        if seg.count >= 4, seg[0] == "v1", seg[1] == "benchmarks", seg[2] == "batches" {
            guard batch(seg[3]) != nil else { throw APIError.status(404, "batch not found") }
            if method == "DELETE" {
                items.removeAll { $0["batch_id"]?.string == seg[3] }
                return Data()
            }
            if method == "POST", seg.last == "stop" { stopBatch(seg[3]) }
            return try encode(batch(seg[3]) ?? .null)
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
