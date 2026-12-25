import Foundation

extension API {
    public func createBenchmark(
        repo: String,
        task: String,
        targets: [ReplayTarget],
        reviewer: JSONValue = .string("auto"),
        permissionMode: String? = nil,
        workerID: String? = nil,
        budgetCapUsd: Double? = nil
    ) async throws -> BenchmarkDetail {
        let targetObjs: [JSONValue] = targets.map { t in
            var o: [String: JSONValue] = [
                "agent": .string(t.agent.rawValue),
                "model": .string(t.model),
            ]
            if let e = t.effort, !e.isEmpty { o["effort"] = .string(e) }
            return .object(o)
        }
        var body: [String: JSONValue] = [
            "repo": .string(repo),
            "task": .string(task),
            "targets": .array(targetObjs),
            "reviewer": reviewer,
        ]
        if let permissionMode, !permissionMode.isEmpty {
            body["permission_mode"] = .string(permissionMode)
        }
        if let workerID, !workerID.isEmpty {
            body["worker_id"] = .string(workerID)
        }
        if let budgetCapUsd {
            body["budget"] = .object(["cap_usd": .number(budgetCapUsd)])
        }
        let data = try await backend.send("POST", "/v1/benchmarks", body: .object(body))
        return try Self.decode(data)
    }

    public func replayRun(
        runID: String,
        targets: [ReplayTarget],
        reviewer: JSONValue = .string("auto"),
        workerID: String? = nil
    ) async throws -> BenchmarkDetail {
        let targetObjs: [JSONValue] = targets.map { t in
            var o: [String: JSONValue] = [
                "agent": .string(t.agent.rawValue),
                "model": .string(t.model),
            ]
            if let e = t.effort, !e.isEmpty { o["effort"] = .string(e) }
            return .object(o)
        }
        var body: [String: JSONValue] = [
            "targets": .array(targetObjs),
            "reviewer": reviewer,
        ]
        if let workerID, !workerID.isEmpty {
            body["worker_id"] = .string(workerID)
        }
        let data = try await backend.send("POST", "/v1/runs/\(runID)/replay", body: .object(body))
        return try Self.decode(data)
    }

    public func benchmarks(repo: String? = nil, limit: Int? = nil) async throws -> [BenchmarkDetail] {
        var parts: [String] = []
        let enc: (String) -> String = { $0.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? $0 }
        if let repo, !repo.isEmpty { parts.append("repo=\(enc(repo))") }
        if let limit { parts.append("limit=\(limit)") }
        let q = parts.isEmpty ? "" : "?\(parts.joined(separator: "&"))"
        return try await get("/v1/benchmarks\(q)")
    }

    public func benchmark(id: String) async throws -> BenchmarkDetail {
        try await get("/v1/benchmarks/\(id)")
    }

    public func deleteBenchmark(id: String) async throws {
        try await call("DELETE", "/v1/benchmarks/\(id)")
    }

    public func confirmBudget(id: String) async throws -> Budget {
        let data = try await backend.send("POST", "/v1/budgets/\(id)/confirm", body: nil)
        return try Self.decode(data)
    }

    public func cancelBudget(id: String) async throws -> Budget {
        let data = try await backend.send("POST", "/v1/budgets/\(id)/cancel", body: nil)
        return try Self.decode(data)
    }

    public func recheckBudget(id: String) async throws -> Budget {
        let data = try await backend.send("POST", "/v1/budgets/\(id)/recheck", body: nil)
        return try Self.decode(data)
    }

    public func exportTrajectories(
        format: String = "trajectories",
        benchmarkID: String? = nil,
        repo: String? = nil,
        runID: String? = nil
    ) async throws -> String {
        let enc: (String) -> String = { $0.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? $0 }
        var parts = ["format=\(enc(format))"]
        if let benchmarkID, !benchmarkID.isEmpty { parts.append("benchmark_id=\(enc(benchmarkID))") }
        if let repo, !repo.isEmpty { parts.append("repo=\(enc(repo))") }
        if let runID, !runID.isEmpty { parts.append("run_id=\(enc(runID))") }
        let data = try await backend.send("GET", "/v1/export/trajectories?\(parts.joined(separator: "&"))", body: nil)
        return String(data: data, encoding: .utf8) ?? ""
    }
}
