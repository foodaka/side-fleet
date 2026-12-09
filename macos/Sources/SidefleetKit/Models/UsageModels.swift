import Foundation

/// Response from `GET /v1/usage`.
public struct UsageResponse: Codable, Sendable, Equatable {
    public var days: Int
    public var resolution: String
    public var since: Date
    public var until: Date
    public var totals: UsageTotals
    public var agents: [AgentUsageRow]
    public var models: [ModelUsageRow]
    public var series: [SeriesPoint]
    public var modelSeries: [String: [ModelSeriesPoint]]
    public var repos: [RepoUsageRow]
    public var machines: [MachineUsageRow]
    public var filters: UsageFilterOptions
    public var limits: [FleetLimitRow]
    public var priceOverrides: [PriceOverride]

    enum CodingKeys: String, CodingKey {
        case days, resolution, since, until, totals, agents, models, series, repos, machines, filters, limits
        case modelSeries = "model_series"
        case priceOverrides = "price_overrides"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        days = (try? c.decode(Int.self, forKey: .days)) ?? 30
        resolution = (try? c.decode(String.self, forKey: .resolution)) ?? "day"
        since = (try? c.decode(String.self, forKey: .since)).flatMap(Timestamp.parse) ?? Date()
        until = (try? c.decode(String.self, forKey: .until)).flatMap(Timestamp.parse) ?? Date()
        totals = (try? c.decode(UsageTotals.self, forKey: .totals)) ?? UsageTotals()
        agents = (try? c.decode([AgentUsageRow].self, forKey: .agents)) ?? []
        models = (try? c.decode([ModelUsageRow].self, forKey: .models)) ?? []
        series = (try? c.decode([SeriesPoint].self, forKey: .series)) ?? []
        modelSeries = (try? c.decode([String: [ModelSeriesPoint]].self, forKey: .modelSeries)) ?? [:]
        repos = (try? c.decode([RepoUsageRow].self, forKey: .repos)) ?? []
        machines = (try? c.decode([MachineUsageRow].self, forKey: .machines)) ?? []
        filters = (try? c.decode(UsageFilterOptions.self, forKey: .filters)) ?? UsageFilterOptions()
        limits = (try? c.decode([FleetLimitRow].self, forKey: .limits)) ?? []
        priceOverrides = (try? c.decode([PriceOverride].self, forKey: .priceOverrides)) ?? []
    }
}

public struct CategoryCost: Codable, Sendable, Equatable {
    public var input: Double
    public var cacheRead: Double
    public var cacheWrite: Double
    public var output: Double
    public var unsplit: Double

    enum CodingKeys: String, CodingKey {
        case input, output, unsplit
        case cacheRead = "cache_read"
        case cacheWrite = "cache_write"
    }

    public init(input: Double = 0, cacheRead: Double = 0, cacheWrite: Double = 0, output: Double = 0, unsplit: Double = 0) {
        self.input = input
        self.cacheRead = cacheRead
        self.cacheWrite = cacheWrite
        self.output = output
        self.unsplit = unsplit
    }
}

public struct ResolvedRate: Codable, Sendable, Equatable {
    public var inputPerM: Double
    public var outputPerM: Double
    public var cacheReadM: Double
    public var cacheWriteM: Double
    public var isOverride: Bool

    enum CodingKeys: String, CodingKey {
        case inputPerM = "input_per_m"
        case outputPerM = "output_per_m"
        case cacheReadM = "cache_read_m"
        case cacheWriteM = "cache_write_m"
        case isOverride = "is_override"
    }
}

public struct PriceOverride: Codable, Sendable, Equatable, Identifiable {
    public var model: String
    public var inputPerM: Double
    public var outputPerM: Double
    public var cacheReadM: Double?
    public var cacheWriteM: Double?
    public var id: String { model }

    enum CodingKeys: String, CodingKey {
        case model
        case inputPerM = "input_per_m"
        case outputPerM = "output_per_m"
        case cacheReadM = "cache_read_m"
        case cacheWriteM = "cache_write_m"
    }
}

public struct UsageTotals: Codable, Sendable, Equatable {
    public var costUsd: Double
    public var tokens: Int64
    public var inputTokens: Int64
    public var cacheReadTokens: Int64
    public var cacheWriteTokens: Int64
    public var outputTokens: Int64
    public var reasoningTokens: Int64
    public var cacheSavingsUsd: Double
    public var runs: Int64
    public var threads: Int64
    public var unpricedTokens: Int64
    public var categoryCost: CategoryCost

    enum CodingKeys: String, CodingKey {
        case tokens, runs, threads
        case costUsd = "cost_usd"
        case inputTokens = "input_tokens"
        case cacheReadTokens = "cache_read_tokens"
        case cacheWriteTokens = "cache_write_tokens"
        case outputTokens = "output_tokens"
        case reasoningTokens = "reasoning_tokens"
        case cacheSavingsUsd = "cache_savings_usd"
        case unpricedTokens = "unpriced_tokens"
        case categoryCost = "category_cost"
    }

    public init(
        costUsd: Double = 0, tokens: Int64 = 0, inputTokens: Int64 = 0, cacheReadTokens: Int64 = 0,
        cacheWriteTokens: Int64 = 0, outputTokens: Int64 = 0, reasoningTokens: Int64 = 0,
        cacheSavingsUsd: Double = 0, runs: Int64 = 0, threads: Int64 = 0, unpricedTokens: Int64 = 0,
        categoryCost: CategoryCost = CategoryCost()
    ) {
        self.costUsd = costUsd
        self.tokens = tokens
        self.inputTokens = inputTokens
        self.cacheReadTokens = cacheReadTokens
        self.cacheWriteTokens = cacheWriteTokens
        self.outputTokens = outputTokens
        self.reasoningTokens = reasoningTokens
        self.cacheSavingsUsd = cacheSavingsUsd
        self.runs = runs
        self.threads = threads
        self.unpricedTokens = unpricedTokens
        self.categoryCost = categoryCost
    }
}

public struct AgentUsageRow: Codable, Sendable, Equatable, Identifiable {
    public var agent: String
    public var costUsd: Double
    public var tokens: Int64
    public var runs: Int64
    public var threads: Int64
    public var costShare: Double
    public var tokenShare: Double
    public var id: String { agent }

    enum CodingKeys: String, CodingKey {
        case agent, tokens, runs, threads
        case costUsd = "cost_usd"
        case costShare = "cost_share"
        case tokenShare = "token_share"
    }
}

public struct ModelUsageRow: Codable, Sendable, Equatable, Identifiable {
    public var agent: String
    public var model: String
    public var costUsd: Double
    public var tokens: Int64
    public var inputTokens: Int64
    public var cacheReadTokens: Int64
    public var cacheWriteTokens: Int64
    public var outputTokens: Int64
    public var reasoningTokens: Int64
    public var cacheSavingsUsd: Double
    public var runs: Int64
    public var unpriced: Bool
    public var costSource: String
    public var costShare: Double
    public var tokenShare: Double
    public var categoryCost: CategoryCost
    public var rate: ResolvedRate?
    public var id: String { "\(agent):\(model)" }

    enum CodingKeys: String, CodingKey {
        case agent, model, tokens, runs, unpriced, rate
        case costUsd = "cost_usd"
        case inputTokens = "input_tokens"
        case cacheReadTokens = "cache_read_tokens"
        case cacheWriteTokens = "cache_write_tokens"
        case outputTokens = "output_tokens"
        case reasoningTokens = "reasoning_tokens"
        case cacheSavingsUsd = "cache_savings_usd"
        case costSource = "cost_source"
        case costShare = "cost_share"
        case tokenShare = "token_share"
        case categoryCost = "category_cost"
    }
}

public struct AgentBucket: Codable, Sendable, Equatable {
    public var costUsd: Double
    public var tokens: Int64

    enum CodingKeys: String, CodingKey {
        case tokens
        case costUsd = "cost_usd"
    }
}

public struct SeriesPoint: Codable, Sendable, Equatable, Identifiable {
    public var bucket: String
    public var costUsd: Double
    public var tokens: Int64
    public var byAgent: [String: AgentBucket]
    public var id: String { bucket }

    enum CodingKeys: String, CodingKey {
        case bucket, tokens
        case costUsd = "cost_usd"
        case byAgent = "by_agent"
    }
}

public struct ModelSeriesPoint: Codable, Sendable, Equatable, Identifiable {
    public var bucket: String
    public var costUsd: Double
    public var tokens: Int64
    public var id: String { bucket }

    enum CodingKeys: String, CodingKey {
        case bucket, tokens
        case costUsd = "cost_usd"
    }
}

public struct RepoUsageRow: Codable, Sendable, Equatable, Identifiable {
    public var repo: String
    public var costUsd: Double
    public var tokens: Int64
    public var runs: Int64
    public var models: Int
    public var id: String { repo }

    enum CodingKeys: String, CodingKey {
        case repo, tokens, runs, models
        case costUsd = "cost_usd"
    }
}

public struct MachineUsageRow: Codable, Sendable, Equatable, Identifiable {
    public var workerID: String
    public var displayName: String
    public var online: Bool
    public var costUsd: Double
    public var tokens: Int64
    public var runs: Int64
    public var agents: [String]
    public var id: String { workerID }

    enum CodingKeys: String, CodingKey {
        case online, tokens, runs, agents
        case workerID = "worker_id"
        case displayName = "display_name"
        case costUsd = "cost_usd"
    }
}

public struct MachineFilterOption: Codable, Sendable, Equatable, Identifiable {
    public var workerID: String
    public var displayName: String
    public var online: Bool
    public var id: String { workerID }

    enum CodingKeys: String, CodingKey {
        case online
        case workerID = "worker_id"
        case displayName = "display_name"
    }
}

public struct UsageFilterOptions: Codable, Sendable, Equatable {
    public var machines: [MachineFilterOption]
    public var agents: [String]
    public var repos: [String]

    public init(machines: [MachineFilterOption] = [], agents: [String] = [], repos: [String] = []) {
        self.machines = machines
        self.agents = agents
        self.repos = repos
    }
}

public struct FleetLimitRow: Codable, Sendable, Equatable, Identifiable {
    public var workerID: String
    public var displayName: String
    public var online: Bool
    public var agent: String
    public var limitedUntil: Date?
    public var signedOut: Bool
    public var id: String { "\(workerID):\(agent)" }

    enum CodingKeys: String, CodingKey {
        case online, agent
        case workerID = "worker_id"
        case displayName = "display_name"
        case limitedUntil = "limited_until"
        case signedOut = "signed_out"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        workerID = try c.decode(String.self, forKey: .workerID)
        displayName = (try? c.decode(String.self, forKey: .displayName)) ?? workerID
        online = (try? c.decode(Bool.self, forKey: .online)) ?? false
        agent = try c.decode(String.self, forKey: .agent)
        limitedUntil = (try? c.decodeIfPresent(String.self, forKey: .limitedUntil)).flatMap(Timestamp.parse)
        signedOut = (try? c.decode(Bool.self, forKey: .signedOut)) ?? false
    }
}

/// Pure formatting helpers matching `web/src/lib/sf/usageFormat.ts`.
public enum UsageFormat {
    public static func usd(_ v: Double) -> String {
        guard v.isFinite else { return "–" }
        if v == 0 { return "$0.00" }
        if v < 0.01 { return "<$0.01" }
        let totalCents = Int64((v * 100.0).rounded())
        let whole = totalCents / 100
        let cents = totalCents % 100
        let raw = String(whole)
        var grouped = ""
        for (idx, ch) in raw.enumerated() {
            let rem = raw.count - idx
            if idx > 0 && rem % 3 == 0 { grouped.append(",") }
            grouped.append(ch)
        }
        return "$\(grouped).\(cents < 10 ? "0" : "")\(cents)"
    }

    public static func tokens(_ n: Int64) -> String {
        guard n > 0 else { return "0" }
        let d = Double(n)
        if d >= 1_000_000_000 {
            return stripTrailingZeros(String(format: "%.2f", d / 1_000_000_000)) + "B"
        }
        if d >= 1_000_000 {
            let s = d >= 100_000_000 ? String(format: "%.1f", d / 1_000_000) : String(format: "%.2f", d / 1_000_000)
            return stripTrailingZeros(s) + "M"
        }
        if d >= 1_000 {
            let s = d >= 100_000 ? String(format: "%.0f", d / 1_000) : String(format: "%.1f", d / 1_000)
            return stripTrailingZeros(s) + "K"
        }
        return "\(n)"
    }

    public static func percent(_ ratio: Double) -> String {
        guard ratio.isFinite, ratio > 0 else { return "0%" }
        if ratio < 0.005 { return "<1%" }
        return "\(Int((ratio * 100).rounded()))%"
    }

    public static func cacheHitRate(input: Int64, cacheRead: Int64, cacheWrite: Int64) -> Double? {
        let total = input + cacheRead + cacheWrite
        return total > 0 ? Double(cacheRead) / Double(total) : nil
    }

    public static func costPerMillion(costUsd: Double, tokens: Int64, unpriced: Bool) -> Double? {
        guard !unpriced, tokens > 0 else { return nil }
        return (costUsd / Double(tokens)) * 1_000_000
    }

    public static func niceMax(_ v: Double) -> Double {
        guard v.isFinite, v > 0 else { return 1 }
        let exp = pow(10, floor(log10(v)))
        let frac = v / exp
        let step: Double = switch frac {
        case ...1.2: 1.2
        case ...1.5: 1.5
        case ...2.0: 2.0
        case ...3.0: 3.0
        case ...5.0: 5.0
        case ...8.0: 8.0
        default: 10.0
        }
        return step * exp
    }

    private static func stripTrailingZeros(_ s: String) -> String {
        guard s.contains(".") else { return s }
        var out = s
        while out.hasSuffix("0") { out.removeLast() }
        if out.hasSuffix(".") { out.removeLast() }
        return out
    }
}
