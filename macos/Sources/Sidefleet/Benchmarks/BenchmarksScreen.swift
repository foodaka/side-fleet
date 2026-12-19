import AppKit
import SidefleetKit
import SwiftUI

struct BenchmarksScreen: View {
    @Environment(Stores.self) private var stores
    let benchmarkID: String?

    @State private var exporting = false

    private var store: BenchmarksStore { stores.benchmarks }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                if let benchmarkID {
                    detailView(id: benchmarkID)
                } else {
                    listView
                }
            }
            .padding(24)
            .frame(maxWidth: 960, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .task(id: benchmarkID) {
            if let benchmarkID {
                await store.loadDetail(id: benchmarkID)
            } else {
                await store.loadList()
            }
        }
    }

    private var listView: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Benchmarks")
                        .font(.title2.weight(.semibold))
                    Text("Replay real tasks across frontier and open-weight models, graded by repo checks and cross-model review.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
                Spacer()
                HStack(spacing: 8) {
                    Button("Export JSONL") { export(format: "trajectories", benchmarkID: nil) }
                        .disabled(exporting)
                    Button("Preferences JSONL") { export(format: "preferences", benchmarkID: nil) }
                        .disabled(exporting)
                    Button {
                        Task { await store.loadList() }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .help("Refresh")
                }
            }

            if let error = store.error {
                Text(error)
                    .font(.callout)
                    .foregroundStyle(.red)
            }

            if store.items.isEmpty && !store.loading {
                VStack(spacing: 8) {
                    Image(systemName: "scale.3d")
                        .font(.largeTitle)
                        .foregroundStyle(.secondary)
                    Text("No benchmarks yet")
                        .font(.headline)
                    Text("Open a finished task and compare models to benchmark open-weight and frontier models on your repo.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 48)
            } else {
                ForEach(store.items) { bench in
                    Button {
                        stores.route = .benchmark(bench.id)
                    } label: {
                        VStack(alignment: .leading, spacing: 10) {
                            Text(bench.title ?? bench.task)
                                .font(.headline)
                                .foregroundStyle(.primary)
                                .lineLimit(1)
                            Text("\(Format.repoLabel(bench.repo)) · \(bench.entries.count) models")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                            HStack(spacing: 8) {
                                ForEach(bench.entries) { entry in
                                    entryPill(entry)
                                }
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(14)
                        .background(.quaternary.opacity(0.45), in: RoundedRectangle(cornerRadius: 10))
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    @ViewBuilder
    private func detailView(id: String) -> some View {
        HStack {
            Button {
                stores.route = .benchmarks
            } label: {
                Label("All benchmarks", systemImage: "chevron.left")
            }
            .buttonStyle(.borderless)
            Spacer()
            Button("Trajectories JSONL") { export(format: "trajectories", benchmarkID: id) }
                .disabled(exporting)
            Button("Preferences JSONL") { export(format: "preferences", benchmarkID: id) }
                .disabled(exporting)
            Button {
                Task { await store.loadDetail(id: id) }
            } label: {
                Image(systemName: "arrow.clockwise")
            }
            Button(role: .destructive) {
                Task {
                    try? await store.delete(id: id)
                    stores.route = .benchmarks
                }
            } label: {
                Image(systemName: "trash")
            }
        }

        if let bench = store.selected, bench.id == id {
            VStack(alignment: .leading, spacing: 6) {
                Text(bench.title ?? bench.task)
                    .font(.title2.weight(.semibold))
                Text(Format.repoLabel(bench.repo))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            VStack(spacing: 8) {
                ForEach(bench.entries) { entry in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(entry.model.isEmpty ? entry.agent.rawValue : entry.model)
                                .font(.headline)
                            if entry.isBaseline {
                                Text("Baseline")
                                    .font(.caption2)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 2)
                                    .background(.quaternary, in: Capsule())
                            }
                            Spacer()
                            if let verdict = entry.verdict {
                                Text(verdict.label)
                                    .font(.caption.weight(.medium))
                                    .foregroundStyle(verdict.verdict == "ship" ? .green : verdict.verdict == "fix" ? .orange : .red)
                            } else {
                                Text(entry.status.rawValue)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            if let cost = entry.costUsd {
                                Text(String(format: "$%.2f", cost))
                                    .font(.caption.monospacedDigit())
                            }
                            Button("Open") {
                                stores.route = .thread(entry.runId)
                            }
                            .buttonStyle(.borderless)
                        }
                        if let summary = entry.verdict?.summary, !summary.isEmpty {
                            Text(summary)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .padding(12)
                    .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: 8))
                }
            }
        } else if store.loading {
            ProgressView()
        } else if let error = store.error {
            Text(error).foregroundStyle(.red)
        }
    }

    private func entryPill(_ entry: BenchmarkEntry) -> some View {
        HStack(spacing: 4) {
            Text(entry.model.isEmpty ? entry.agent.rawValue : entry.model)
                .font(.caption.weight(.medium))
            if let verdict = entry.verdict {
                Text(verdict.label)
                    .font(.caption)
                    .foregroundStyle(verdict.verdict == "ship" ? .green : verdict.verdict == "fix" ? .orange : .red)
            } else {
                Text(entry.status.rawValue)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(.background, in: RoundedRectangle(cornerRadius: 6))
    }

    private func export(format: String, benchmarkID: String?) {
        exporting = true
        Task {
            defer { exporting = false }
            do {
                let jsonl = try await store.exportJSONL(format: format, benchmarkID: benchmarkID)
                let pb = NSPasteboard.general
                pb.clearContents()
                pb.setString(jsonl, forType: .string)
                let count = jsonl.split(separator: "\n").count
                stores.toasts.show("Copied \(count) \(format) line\(count == 1 ? "" : "s") to clipboard")
            } catch {
                stores.toasts.show(error.localizedDescription)
            }
        }
    }
}
