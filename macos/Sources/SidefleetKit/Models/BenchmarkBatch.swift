import Foundation

/// A past task that can be replayed from exactly where it started
/// (`GET /v1/benchmarks/replayable`).
public struct ReplayableTask: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var title: String
    public var repo: String
    public var agent: AgentID
    public var model: String
    public var effort: String?
    public var createdAt: String
    public var workerId: String
    public var machine: String
    /// Agents its machine has; replays run there.
    public var agents: [AgentID]

    enum CodingKeys: String, CodingKey {
        case id, title, repo, agent, model, effort, machine, agents
        case createdAt = "created_at"
        case workerId = "worker_id"
    }
}

/// How one model did over every task in a batch, as the server counted it.
public struct BatchStanding: Sendable, Hashable, Decodable {
    public enum Outcome: String, Sendable, Hashable, Decodable {
        case running
        case tooFew = "too_few"
        case holdsUp = "holds_up"
        case fallsShort = "falls_short"

        public var label: String {
            switch self {
            case .running: "Running"
            case .tooFew: "Too few to say"
            case .holdsUp: "Holds up"
            case .fallsShort: "Falls short"
            }
        }
    }

    public var agent: AgentID
    public var model: String
    public var effort: String?
    public var shipped: Int
    public var judged: Int
    public var failed: Int
    public var pending: Int
    public var leftOut: Int
    /// Tasks where the original was judged too, and what each side shipped of them.
    public var paired: Int
    public var pairedShipped: Int
    public var originalShipped: Int
    public var costTasks: Int
    public var costUsd: Double
    public var originalCostUsd: Double
    public var timeTasks: Int
    public var durationMs: Int64
    public var originalDurationMs: Int64
    public var selfJudged: Bool
    public var originalSelfJudged: Bool
    public var outcome: Outcome

    enum CodingKeys: String, CodingKey {
        case agent, model, effort, shipped, judged, failed, pending, paired, outcome
        case leftOut = "left_out"
        case pairedShipped = "paired_shipped"
        case originalShipped = "original_shipped"
        case costTasks = "cost_tasks"
        case costUsd = "cost_usd"
        case originalCostUsd = "original_cost_usd"
        case timeTasks = "time_tasks"
        case durationMs = "duration_ms"
        case originalDurationMs = "original_duration_ms"
        case selfJudged = "self_judged"
        case originalSelfJudged = "original_self_judged"
    }

    private static func tasks(_ n: Int) -> String { "\(n) task\(n == 1 ? "" : "s")" }

    /// The answer in one or two sentences.
    public var answer: String {
        switch outcome {
        case .running:
            "\(Self.tasks(judged)) judged so far, \(pending) still going."
        case .tooFew:
            paired == 0
                ? "No task could be judged on both sides, so there is nothing to compare."
                : "Only \(Self.tasks(paired)) could be judged on both sides. It takes at least 5 for an answer."
        case .holdsUp, .fallsShort:
            "Would have shipped \(pairedShipped) of \(Self.tasks(paired)). Your originals shipped \(originalShipped)."
        }
    }

    /// "84% cheaper", "12% more expensive", or nil when the costs don't compare.
    public var costChange: String? {
        guard costTasks > 0, originalCostUsd > 0 else { return nil }
        let pct = Int(((1 - costUsd / originalCostUsd) * 100).rounded())
        return pct == 0 ? "Same cost" : pct > 0 ? "\(pct)% cheaper" : "\(-pct)% more expensive"
    }

    /// "1.8x faster", "2x slower", or nil without times.
    public var timeChange: String? {
        guard timeTasks > 0, durationMs > 0, originalDurationMs > 0 else { return nil }
        let r = Double(durationMs) / Double(originalDurationMs)
        let x = ((r >= 1 ? r : 1 / r) * 10).rounded() / 10
        if x == 1 { return "Same speed" }
        let shown = x == x.rounded() ? String(Int(x)) : String(x)
        return "\(shown)x \(r > 1 ? "slower" : "faster")"
    }

    /// What was counted against the model, left out or only partly known, or nil when nothing was.
    public var footnote: String? {
        var parts: [String] = []
        if failed > 0 { parts.append("\(failed) failed to finish and count as not shipped.") }
        if leftOut > 0 { parts.append("\(leftOut) left out: not judged on both sides, or not a fair comparison.") }
        // Only what is shown: without any costs or times there is nothing to explain.
        let cost = costTasks < paired ? costTasks : 0
        let time = timeTasks < paired ? timeTasks : 0
        if cost > 0, cost == time {
            parts.append("Cost and time cover the \(Self.tasks(cost)) where both sides have them.")
        } else {
            if cost > 0 { parts.append("Cost covers the \(Self.tasks(cost)) where both sides have one.") }
            if time > 0 { parts.append("Time covers the \(Self.tasks(time)) where both sides have one.") }
        }
        if selfJudged { parts.append("The judge is this same model, so take its verdicts with care.") }
        if originalSelfJudged { parts.append("The judge is the same model that did some of your originals, so it may favour them.") }
        return parts.isEmpty ? nil : parts.joined(separator: " ")
    }

    /// Best first: an answer before none, then the most shipped, then the cheapest per task.
    public static func ranked(_ standings: [BatchStanding]) -> [BatchStanding] {
        func order(_ o: Outcome) -> Int {
            switch o {
            case .holdsUp: 0
            case .fallsShort: 1
            case .tooFew: 2
            case .running: 3
            }
        }
        func rate(_ s: BatchStanding) -> Double { s.paired > 0 ? Double(s.pairedShipped) / Double(s.paired) : 0 }
        // Without a cost it can't win on price.
        func cost(_ s: BatchStanding) -> Double { s.costTasks > 0 ? s.costUsd / Double(s.costTasks) : .infinity }
        return standings.sorted { a, b in
            if order(a.outcome) != order(b.outcome) { return order(a.outcome) < order(b.outcome) }
            if rate(a) != rate(b) { return rate(a) > rate(b) }
            return cost(a) < cost(b)
        }
    }
}

/// Several past tasks replayed at once (`/v1/benchmarks/batches/:id`).
public struct BenchmarkBatch: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var repos: [String]
    public var createdAt: String
    public var judge: BenchmarkJudge?
    public var active: Bool
    public var standings: [BatchStanding]
    public var benchmarks: [BenchmarkDetail]

    public var finishedTasks: Int { benchmarks.filter { !$0.isActive }.count }

    enum CodingKeys: String, CodingKey {
        case id, repos, judge, active, standings, benchmarks
        case createdAt = "created_at"
    }
}

/// A row of the Benchmarks list: one benchmark, or a whole batch.
public enum BenchmarkListItem: Sendable, Hashable, Identifiable {
    case single(BenchmarkDetail)
    case batch(id: String, [BenchmarkDetail])

    public var id: String {
        switch self {
        case .single(let b): b.id
        case .batch(let id, _): id
        }
    }

    /// Each batch becomes one item, where its newest benchmark was.
    public static func group(_ benchmarks: [BenchmarkDetail]) -> [BenchmarkListItem] {
        let batches = Dictionary(grouping: benchmarks.filter { $0.batchId != nil }, by: { $0.batchId ?? "" })
        var seen = Set<String>()
        return benchmarks.compactMap { b in
            guard let id = b.batchId else { return .single(b) }
            return seen.insert(id).inserted ? .batch(id: id, batches[id] ?? []) : nil
        }
    }
}
