import Foundation
import Observation

/// State for the Usage screen: window, metric view, breakdown tab, filters, and price overrides.
@MainActor
@Observable
public final class UsageStore {
    public enum Period: Int, CaseIterable, Identifiable, Sendable {
        case day = 1
        case week = 7
        case month = 30
        case quarter = 90
        public var id: Int { rawValue }
        public var label: String { self == .day ? "24h" : "\(rawValue)d" }
    }

    public enum Metric: String, CaseIterable, Identifiable, Sendable {
        case cost = "Cost"
        case tokens = "Tokens"
        case limits = "Limits"
        public var id: String { rawValue }
    }

    public enum Breakdown: String, CaseIterable, Identifiable, Sendable {
        case model = "Model"
        case time = "Day"
        case repo = "Repo"
        case machine = "Machine"
        public var id: String { rawValue }
    }

    private let api: API
    public var period: Period = .month
    public var metric: Metric = .cost
    public var breakdown: Breakdown = .model
    public var selectedMachines: Set<String> = []
    public var selectedAgents: Set<String> = []
    public var selectedRepos: Set<String> = []
    public var focusedAgent: String?

    public private(set) var data: UsageResponse?
    public private(set) var loading = false
    public private(set) var error: String?
    @ObservationIgnored private var requestSeq = 0

    public init(api: API) {
        self.api = api
    }

    public var hasFilters: Bool {
        !selectedMachines.isEmpty || !selectedAgents.isEmpty || !selectedRepos.isEmpty || focusedAgent != nil
    }

    public var sortedAgents: [AgentUsageRow] {
        (data?.agents ?? []).sorted {
            metric == .tokens
                ? $0.tokens > $1.tokens
                : ($0.costUsd != $1.costUsd ? $0.costUsd > $1.costUsd : $0.tokens > $1.tokens)
        }
    }

    public var sortedModels: [ModelUsageRow] {
        (data?.models ?? []).sorted {
            metric == .tokens
                ? $0.tokens > $1.tokens
                : ($0.costUsd != $1.costUsd ? $0.costUsd > $1.costUsd : $0.tokens > $1.tokens)
        }
    }

    public var sortedRepos: [RepoUsageRow] {
        (data?.repos ?? []).sorted {
            metric == .tokens ? $0.tokens > $1.tokens : $0.costUsd > $1.costUsd
        }
    }

    public var sortedMachines: [MachineUsageRow] {
        (data?.machines ?? []).sorted {
            metric == .tokens ? $0.tokens > $1.tokens : $0.costUsd > $1.costUsd
        }
    }

    public func resetFilters() {
        selectedMachines.removeAll()
        selectedAgents.removeAll()
        selectedRepos.removeAll()
        focusedAgent = nil
    }

    /// Another org: its numbers aren't these.
    public func reset() {
        requestSeq += 1
        data = nil
        error = nil
        loading = false
        resetFilters()
    }

    public func load() async {
        requestSeq += 1
        let seq = requestSeq
        loading = true
        defer { if seq == requestSeq { loading = false } }
        do {
            let agentsArg = focusedAgent.map { [$0] } ?? Array(selectedAgents).sorted()
            let res = try await api.usage(
                days: period.rawValue,
                machines: Array(selectedMachines).sorted(),
                agents: agentsArg,
                repos: Array(selectedRepos).sorted()
            )
            guard seq == requestSeq else { return }
            data = res
            error = nil
        } catch {
            guard seq == requestSeq else { return }
            self.error = error.localizedDescription
        }
    }

    public func savePrice(model: String, inputPerM: Double, outputPerM: Double, cacheReadM: Double?) async throws {
        _ = try await api.setUsagePrice(
            model: model,
            inputPerM: inputPerM,
            outputPerM: outputPerM,
            cacheReadM: cacheReadM
        )
        await load()
    }

    public func deletePrice(model: String? = nil) async throws {
        try await api.deleteUsagePrice(model: model)
        await load()
    }
}
