import Foundation

public struct BenchmarkStanding: Identifiable, Sendable {
    public let id: ReplayTarget
    public let shipped: Int
    public let reviewed: Int
    public let cost: Double?
    public let durationMs: Double?
    public var rate: Double { Double(shipped) / Double(reviewed) }

    public static func leaderboard(_ benchmarks: [BenchmarkDetail]) -> [BenchmarkStanding] {
        var seen = Set<String>()
        var groups: [ReplayTarget: [BenchmarkEntry]] = [:]
        for benchmark in benchmarks {
            for entry in benchmark.entries {
                // A replay can reuse the same baseline in several benchmarks.
                guard entry.status == .succeeded, entry.reviewStatus == .succeeded,
                      let verdict = entry.verdict?.verdict, ["ship", "fix", "start_over"].contains(verdict),
                      seen.insert(entry.runId).inserted else { continue }
                let target = ReplayTarget(agent: entry.agent, model: entry.model,
                                          effort: entry.effort == "" ? nil : entry.effort)
                groups[target, default: []].append(entry)
            }
        }
        func mean(_ values: [Double]) -> Double? {
            let known = values.filter { $0.isFinite && $0 >= 0 }
            return known.isEmpty ? nil : known.reduce(0, +) / Double(known.count)
        }
        return groups.map { target, runs in
            BenchmarkStanding(id: target, shipped: runs.filter { $0.verdict?.verdict == "ship" }.count,
                              reviewed: runs.count, cost: mean(runs.compactMap(\.costUsd)),
                              durationMs: mean(runs.compactMap(\.durationMs).map(Double.init)))
        }.sorted { a, b in
            if a.rate != b.rate { return a.rate > b.rate }
            if a.reviewed != b.reviewed { return a.reviewed > b.reviewed }
            return (a.id.agent.rawValue, a.id.model, a.id.effort ?? "") <
                   (b.id.agent.rawValue, b.id.model, b.id.effort ?? "")
        }
    }
}
