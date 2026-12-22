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
    public var ok: Bool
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
        let pass = checks.filter(\.ok).count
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
    /// The reviewer wasn't told who did the work. Only these verdicts count in a batch.
    public var reviewBlind: Bool?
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
    /// Whether the review came from the benchmark's judge; nil without a fixed judge or a review.
    public var judgeMatches: Bool?
    /// The reviewer was the same agent and model that did the work.
    public var selfJudged: Bool?
    /// Whether the entry started from the baseline's files; nil when unknown.
    public var sameStart: Bool?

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
        case reviewBlind = "review_blind"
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
        case judgeMatches = "judge_matches"
        case selfJudged = "self_judged"
        case sameStart = "same_start"
    }

    /// Why a batch doesn't count this entry's verdict, or nil when it does. Mirrors `outcome`
    /// in the server's benchmark_batches.rs.
    public var leftOut: String? {
        if sameStart == false { return "It started from different files than the original." }
        guard verdict != nil else { return nil }
        if judgeMatches == false { return "Another reviewer judged it, not the judge of this replay." }
        return reviewBlind == true ? nil : "Its reviewer knew who did the work."
    }

    /// Why this entry's verdict might not compare with the others, or nil when it does: it
    /// started from different files than the baseline, a reviewer other than the judge reviewed
    /// it (its machine couldn't run the judge), or the judge graded its own work.
    public func caveat(judge: BenchmarkJudge?) -> BenchmarkCaveat? {
        if sameStart == false && !isBaseline {
            return BenchmarkCaveat(label: "Different start", detail: "Started from different files than the baseline, so it didn't face the same code.")
        }
        if judgeMatches == false, let judge {
            let reviewer = Format.agentModel(reviewAgent, reviewModel ?? "")
            let wanted = Format.agentModel(judge.agent, judge.model)
            return BenchmarkCaveat(
                label: "Other reviewer",
                detail: "Reviewed by \(reviewer), not the judge (\(wanted)), because its machine couldn't run the judge."
            )
        }
        if selfJudged == true {
            return BenchmarkCaveat(label: "Reviewed itself", detail: "The judge is the same agent and model that did this work.")
        }
        return nil
    }
}

/// A short label and the whole reason an entry doesn't compare cleanly.
public struct BenchmarkCaveat: Sendable, Hashable {
    public var label: String
    public var detail: String
}

/// The one reviewer that judges every entry in a benchmark.
public struct BenchmarkJudge: Sendable, Hashable, Decodable {
    public var agent: AgentID
    /// Empty means the agent's default model.
    public var model: String
    public var effort: String?
}

public struct BenchmarkDetail: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var sourceRunId: String
    public var repo: String
    public var task: String
    public var title: String?
    public var reviewer: JSONValue?
    /// The fixed judge, for benchmarks made since judges were fixed.
    public var judge: BenchmarkJudge?
    /// The finished reviews came from more than one agent or model.
    public var judgesDiffer: Bool?
    /// The batch it was started in, when several tasks were replayed at once, and that batch's size.
    public var batchId: String?
    public var batchSize: Int?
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
        case repo, task, title, reviewer, judge
        case judgesDiffer = "judges_differ"
        case batchId = "batch_id"
        case batchSize = "batch_size"
        case createdAt = "created_at"
        case entries
    }
}
