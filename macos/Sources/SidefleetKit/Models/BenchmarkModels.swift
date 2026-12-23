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
    public var verdict: BenchmarkVerdict?
    public var inputTokens: Int64
    public var outputTokens: Int64
    public var cacheReadTokens: Int64
    public var cacheWriteTokens: Int64
    public var reasoningTokens: Int64
    public var costUsd: Double?
    public var costSource: String?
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
        case verdict
        case inputTokens = "input_tokens"
        case outputTokens = "output_tokens"
        case cacheReadTokens = "cache_read_tokens"
        case cacheWriteTokens = "cache_write_tokens"
        case reasoningTokens = "reasoning_tokens"
        case costUsd = "cost_usd"
        case costSource = "cost_source"
        case diffFiles = "diff_files"
        case diffAdded = "diff_added"
        case diffRemoved = "diff_removed"
        case usedSnapshot = "used_snapshot"
        case judgeMatches = "judge_matches"
        case selfJudged = "self_judged"
        case sameStart = "same_start"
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

public enum BudgetStatus: String, Sendable, Hashable, Decodable {
    case preparing
    case insufficientBalance = "insufficient_balance"
    case awaitingConfirmation = "awaiting_confirmation"
    case ready
    case completed
    case exhausted
    case failed
    case cancelled
    case expired
}

public struct Budget: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var workerId: String
    public var benchmarkId: String?
    public var fundingMode: String
    public var capMicros: Int64
    public var entryCapMicros: Int64
    public var entrySlotsTotal: Int
    public var judgeCapMicros: Int64
    public var judgeSlotsTotal: Int
    public var judgeSlotsUsed: Int
    public var spentMicros: Int64
    public var openrouterBalanceMicros: Int64?
    public var status: BudgetStatus
    public var error: String?

    public var capUsd: Double { Double(capMicros) / 1_000_000.0 }
    public var entryCapUsd: Double { Double(entryCapMicros) / 1_000_000.0 }
    public var spentUsd: Double { Double(spentMicros) / 1_000_000.0 }
    public var balanceUsd: Double? { openrouterBalanceMicros.map { Double($0) / 1_000_000.0 } }

    enum CodingKeys: String, CodingKey {
        case id
        case workerId = "worker_id"
        case benchmarkId = "benchmark_id"
        case fundingMode = "funding_mode"
        case capMicros = "cap_micros"
        case entryCapMicros = "entry_cap_micros"
        case entrySlotsTotal = "entry_slots_total"
        case judgeCapMicros = "judge_cap_micros"
        case judgeSlotsTotal = "judge_slots_total"
        case judgeSlotsUsed = "judge_slots_used"
        case spentMicros = "spent_micros"
        case openrouterBalanceMicros = "openrouter_balance_micros"
        case status
        case error
    }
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
    public var createdAt: String
    public var budget: Budget?
    public var judgeNote: String?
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
        case createdAt = "created_at"
        case budget
        case judgeNote = "judge_note"
        case entries
    }
}
