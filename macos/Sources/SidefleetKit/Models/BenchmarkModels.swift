import Foundation

/// A candidate `(agent, model, effort)` target for `POST /v1/runs/:id/replay`.
public struct ReplayTarget: Sendable, Hashable {
    public var agent: AgentID
    public var model: String
    public var effort: String?

    public init(agent: AgentID, model: String = "", effort: String? = nil) {
        self.agent = agent
        self.model = model
        self.effort = effort
    }
}

public struct BenchmarkVerdictCheck: Sendable, Hashable, Decodable {
    public var name: String
    public var status: String
    public var note: String?
}

public struct BenchmarkVerdict: Sendable, Hashable, Decodable {
    public var verdict: String
    public var summary: String?
    public var reasons: [String]?
    public var checks: [BenchmarkVerdictCheck]?

    public var label: String {
        switch verdict {
        case "ship": "Ship"
        case "fix": "Needs fixes"
        case "start_over": "Start over"
        default: verdict
        }
    }

    public var checksPassed: (pass: Int, total: Int)? {
        guard let checks, !checks.isEmpty else { return nil }
        let pass = checks.filter { $0.status == "pass" }.count
        return (pass, checks.count)
    }
}

public struct BenchmarkEntry: Sendable, Hashable, Decodable, Identifiable {
    public var id: String { runId }
    public var runId: String
    public var isBaseline: Bool
    public var position: Int
    public var agent: AgentID
    public var model: String
    public var effort: String?
    public var status: RunStatus
    public var createdAt: String
    public var startedAt: String?
    public var finishedAt: String?
    public var durationMs: Int64?
    public var reviewRunId: String?
    public var reviewStatus: RunStatus?
    public var reviewAgent: AgentID?
    public var reviewModel: String?
    public var verdict: BenchmarkVerdict?
    public var inputTokens: Int64
    public var outputTokens: Int64
    public var cacheReadTokens: Int64
    public var cacheWriteTokens: Int64
    public var reasoningTokens: Int64
    public var costUsd: Double?
    public var diffFiles: Int64
    public var diffAdded: Int64
    public var diffRemoved: Int64
    public var usedSnapshot: Bool

    public var totalTokens: Int64 {
        inputTokens + outputTokens + cacheReadTokens + cacheWriteTokens + reasoningTokens
    }

    public var isActive: Bool {
        status == .queued || status == .running || reviewStatus == .queued || reviewStatus == .running
    }

    enum CodingKeys: String, CodingKey {
        case runId = "run_id"
        case isBaseline = "is_baseline"
        case position, agent, model, effort, status
        case createdAt = "created_at"
        case startedAt = "started_at"
        case finishedAt = "finished_at"
        case durationMs = "duration_ms"
        case reviewRunId = "review_run_id"
        case reviewStatus = "review_status"
        case reviewAgent = "review_agent"
        case reviewModel = "review_model"
        case verdict
        case inputTokens = "input_tokens"
        case outputTokens = "output_tokens"
        case cacheReadTokens = "cache_read_tokens"
        case cacheWriteTokens = "cache_write_tokens"
        case reasoningTokens = "reasoning_tokens"
        case costUsd = "cost_usd"
        case diffFiles = "diff_files"
        case diffAdded = "diff_added"
        case diffRemoved = "diff_removed"
        case usedSnapshot = "used_snapshot"
    }
}

public struct BenchmarkDetail: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var sourceRunId: String
    public var repo: String
    public var task: String
    public var title: String?
    public var reviewer: JSONValue?
    public var createdAt: String
    public var entries: [BenchmarkEntry]

    public var isActive: Bool {
        entries.contains(where: \.isActive)
    }

    public var baseline: BenchmarkEntry? {
        entries.first(where: \.isBaseline)
    }

    enum CodingKeys: String, CodingKey {
        case id
        case sourceRunId = "source_run_id"
        case repo, task, title, reviewer
        case createdAt = "created_at"
        case entries
    }
}
