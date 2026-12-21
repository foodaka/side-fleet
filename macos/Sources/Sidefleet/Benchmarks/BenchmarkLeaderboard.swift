import SidefleetKit
import SwiftUI

struct BenchmarkLeaderboard: View {
    let benchmarks: [BenchmarkDetail]
    @State private var expanded = false

    var body: some View {
        let rows = BenchmarkStanding.leaderboard(benchmarks)
        if !rows.isEmpty {
            VStack(alignment: .leading, spacing: 12) {
                HStack {
                    Text("Model leaderboard").font(.headline)
                    Spacer()
                    Text(benchmarks.count == 1 ? "Latest benchmark" : "Latest \(benchmarks.count) benchmarks")
                        .font(.caption).foregroundStyle(.secondary)
                }
                Grid(alignment: .leading, horizontalSpacing: 18, verticalSpacing: 10) {
                    GridRow {
                        Text("Model")
                        Text("Ship rate")
                        Text("Avg. cost").gridColumnAlignment(.trailing)
                        Text("Avg. time").gridColumnAlignment(.trailing)
                    }
                    .font(.caption).foregroundStyle(.secondary)
                    ForEach(rows.prefix(expanded ? rows.count : 5)) { row in
                        Divider()
                        GridRow {
                            HStack {
                                AgentIcon(agent: row.id.agent, size: 17)
                                VStack(alignment: .leading) {
                                    Text(row.id.model.isEmpty ? "Default model" : row.id.model)
                                        .fontWeight(.medium).fixedSize(horizontal: false, vertical: true)
                                    Text([Format.agentName(row.id.agent), row.id.effort].compactMap { $0 }.joined(separator: " · "))
                                        .font(.caption).foregroundStyle(.secondary)
                                }
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            VStack(alignment: .leading, spacing: 4) {
                                HStack {
                                    Text("\(Int((row.rate * 100).rounded()))%").fontWeight(.semibold)
                                    Text("\(row.shipped)/\(row.reviewed)").font(.caption).foregroundStyle(.secondary)
                                }
                                ProgressView(value: row.rate).tint(.green).accessibilityHidden(true)
                            }
                            .frame(width: 128, alignment: .leading)
                            Text(row.cost.map(UsageFormat.usd) ?? "–")
                            Text(row.durationMs.map(duration) ?? "–")
                        }
                        .monospacedDigit()
                        .accessibilityElement(children: .combine)
                    }
                }
                if rows.count > 5 {
                    Button(expanded ? "Show top 5" : "Show all \(rows.count) models") { expanded.toggle() }
                }
                Text("Ship rate is the share of reviewed runs that earned Ship. Each run counts once. Tasks and reviewers may vary. Averages skip missing values.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            .padding(14)
            .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 12))
        }
    }

    private func duration(_ milliseconds: Double) -> String {
        let seconds = Int((milliseconds / 1000).rounded())
        if seconds < 60 { return "\(seconds)s" }
        return seconds % 60 == 0 ? "\(seconds / 60)m" : "\(seconds / 60)m \(seconds % 60)s"
    }
}
