import AppKit
import SidefleetKit
import SwiftUI

struct BenchmarksScreen: View {
    @Environment(Stores.self) private var stores
    let benchmarkID: String?

    @State private var exporting = false
    @State private var newBenchmarkOpen = false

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
        .sheet(isPresented: $newBenchmarkOpen) {
            NewBenchmarkSheet()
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
                    Text("Compare models on the same task. See which earn Ship, how long they take and what they cost.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
                Spacer()
                HStack(spacing: 8) {
                    Button("New benchmark", systemImage: "plus") { newBenchmarkOpen = true }
                        .buttonStyle(PrimaryButtonStyle())
                        .fixedSize()
                    Menu("Export") {
                        Button("Trajectories JSONL") { export(format: "trajectories", benchmarkID: nil) }
                        Button("Preferences JSONL") { export(format: "preferences", benchmarkID: nil) }
                    }
                    .fixedSize()
                    .disabled(exporting)
                    Button {
                        Task { await store.loadList() }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .help("Refresh")
                }
            }

            if store.repos.count > 1 {
                Picker("Repository", selection: Binding(get: { store.repoFilter }, set: { repo in
                    store.repoFilter = repo
                    Task { await store.loadList() }
                })) {
                    Text("All repos").tag("")
                    ForEach(store.repos, id: \.self) { repo in
                        Text(Format.repoLabel(repo)).tag(repo)
                    }
                }
                .fixedSize()
            }

            if store.error == nil { BenchmarkLeaderboard(benchmarks: store.items) }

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
                    Text("Start a new task across multiple models or replay a finished one to compare verdicts, checks, and cost.")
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
                if let judge = bench.judge {
                    Label {
                        Text("Every entry is reviewed by ") + Text(Format.agentModel(judge.agent, judge.model)).foregroundStyle(.primary)
                    } icon: {
                        Image(systemName: "checkmark.seal")
                    }
                    .font(.caption)
                    .foregroundStyle(.secondary)
                }
            }

            if let note = bench.judgeNote, !note.isEmpty {
                Label(note, systemImage: "info.circle")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.orange.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
            }

            if let budget = bench.budget {
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Label("OpenRouter budget", systemImage: "creditcard")
                            .font(.subheadline.weight(.semibold))
                        Spacer()
                        Text(String(format: "$%.2f spent / $%.2f cap", budget.spentUsd, budget.capUsd))
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                    Text(String(format: "%d models · $%.2f each on %@", budget.entrySlotsTotal, budget.entryCapUsd, budget.workerId))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    if let err = budget.error, !err.isEmpty {
                        Text(err)
                            .font(.caption)
                            .foregroundStyle(.red)
                    }
                    let canCancel = budget.status == .preparing
                        || budget.status == .insufficientBalance
                        || budget.status == .awaitingConfirmation
                        || budget.status == .ready
                    if budget.status == .awaitingConfirmation || budget.status == .insufficientBalance || canCancel {
                        HStack(spacing: 8) {
                            if budget.status == .awaitingConfirmation {
                                Button("Confirm & start") {
                                    Task {
                                        do {
                                            try await store.confirmBudget(id: budget.id, benchmarkID: bench.id)
                                        } catch {
                                            stores.toasts.show(error.localizedDescription)
                                        }
                                    }
                                }
                                .buttonStyle(.borderedProminent)
                                .controlSize(.small)
                            }
                            if budget.status == .insufficientBalance {
                                Link("Top up on OpenRouter", destination: URL(string: "https://openrouter.ai/settings/credits")!)
                                    .font(.caption.weight(.medium))
                                Button("Recheck balance") {
                                    Task {
                                        do {
                                            try await store.recheckBudget(id: budget.id, benchmarkID: bench.id)
                                        } catch {
                                            stores.toasts.show(error.localizedDescription)
                                        }
                                    }
                                }
                                .controlSize(.small)
                            }
                            if canCancel {
                                Button("Cancel") {
                                    Task {
                                        do {
                                            try await store.cancelBudget(id: budget.id, benchmarkID: bench.id)
                                        } catch {
                                            stores.toasts.show(error.localizedDescription)
                                        }
                                    }
                                }
                                .controlSize(.small)
                            }
                        }
                    }
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: 8))
            }

            if bench.judgesDiffer == true {
                Label(
                    "Different agents reviewed these entries, so their verdicts don't compare directly. Each entry says who reviewed it.",
                    systemImage: "exclamationmark.triangle"
                )
                .font(.callout)
                .foregroundStyle(.orange)
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(.orange.opacity(0.1), in: RoundedRectangle(cornerRadius: 8))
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
                                Text(entry.status.label)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            if let cost = entry.costUsd {
                                HStack(spacing: 4) {
                                    Text(String(format: "$%.2f", cost))
                                        .font(.caption.monospacedDigit())
                                    if entry.costSource == "openrouter_key" {
                                        Text("Actual")
                                            .font(.caption2.weight(.medium))
                                            .foregroundStyle(.green)
                                            .padding(.horizontal, 5)
                                            .padding(.vertical, 1)
                                            .background(.green.opacity(0.12), in: Capsule())
                                            .help("Authoritative OpenRouter billed cost")
                                    }
                                }
                            }
                            Button("Open") {
                                stores.route = .thread(entry.runId)
                            }
                            .buttonStyle(.borderless)
                        }
                        if let caveat = entry.caveat(judge: bench.judge) {
                            Label(caveat.label, systemImage: "exclamationmark.triangle")
                                .font(.caption)
                                .foregroundStyle(.orange)
                                .help(caveat.detail)
                        }
                        if let summary = entry.verdict?.summary, !summary.isEmpty {
                            // Name the reviewer, so verdicts from different reviewers aren't read as one scale.
                            (Text(entry.reviewAgent.map { "\(Format.agentModel($0, entry.reviewModel ?? "")): " } ?? "").foregroundStyle(.primary)
                                + Text(summary))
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
                Text(entry.status.label)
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

private struct NewBenchmarkSheet: View {
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss

    @State private var repo = ""
    @State private var task = ""
    @State private var baselineAgent: AgentID = .claude
    @State private var baselineModel = "sonnet"
    @State private var candidateAgent: AgentID = .opencode
    @State private var candidateModel = ""
    @State private var useBudget = false
    @State private var budgetWorkerID = ""
    @State private var budgetCapText = "5.00"
    @State private var busy = false
    @State private var error: String?

    private var budgetWorkers: [Worker] {
        stores.fleet.workers.filter { $0.capabilities.openrouterBudget?.enabled == true }
    }

    private var parsedBudgetCapUsd: Double? {
        guard let v = Double(budgetCapText.trimmingCharacters(in: .whitespaces)), v.isFinite, v > 0 else {
            return nil
        }
        return v
    }

    private var budgetInvalid: Bool {
        useBudget && (budgetWorkerID.isEmpty || parsedBudgetCapUsd == nil)
    }

    private var repos: [String] {
        var set = Set<String>()
        for w in stores.fleet.workers where w.online {
            for r in w.capabilities.repos { set.insert(r.key) }
        }
        return set.sorted()
    }

    /// The repo you're working in: the composer's, else your latest task's, else a pinned one.
    private var startingRepo: String {
        let last = stores.newTask.repo
        let pinned = (stores.fleet.added ?? []).sorted { Format.repoLabel($0) < Format.repoLabel($1) }
        return ([last] + stores.fleet.taskRepos + pinned).first { repos.contains($0) } ?? repos.first ?? ""
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("New benchmark")
                .font(.title3.weight(.semibold))
            Text("Race two models in parallel worktrees on a new task and compare review verdicts, checks, and cost.")
                .font(.callout)
                .foregroundStyle(.secondary)

            RepoMenuPill(value: repo, repos: repos, maxLabelWidth: 300, onPick: { repo = $0 })
                .overlay(Capsule().stroke(SF.border))

            TextEditor(text: $task)
                .font(.body)
                .frame(height: 84)
                .overlay(RoundedRectangle(cornerRadius: 6).stroke(.separator))

            HStack {
                Text("Baseline")
                    .font(.caption.weight(.medium))
                    .frame(width: 64, alignment: .leading)
                Picker("", selection: $baselineAgent) {
                    ForEach(AgentID.allCases) { a in Text(a.rawValue).tag(a) }
                }
                .labelsHidden()
                .frame(width: 120)
                TextField("Model (e.g. sonnet)", text: $baselineModel)
                    .textFieldStyle(.roundedBorder)
            }

            HStack {
                Text("Candidate")
                    .font(.caption.weight(.medium))
                    .frame(width: 64, alignment: .leading)
                Picker("", selection: $candidateAgent) {
                    ForEach(AgentID.allCases) { a in Text(a.rawValue).tag(a) }
                }
                .labelsHidden()
                .frame(width: 120)
                TextField("Model (e.g. openrouter/deepseek/deepseek-v3)", text: $candidateModel)
                    .textFieldStyle(.roundedBorder)
            }

            if !budgetWorkers.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Toggle("OpenRouter budget cap", isOn: $useBudget)
                        .font(.caption.weight(.medium))
                    if useBudget {
                        HStack(spacing: 8) {
                            Picker("Machine", selection: $budgetWorkerID) {
                                ForEach(budgetWorkers) { w in
                                    Text(w.displayName.isEmpty ? w.id : w.displayName).tag(w.id)
                                }
                            }
                            .frame(width: 200)
                            Text("Cap ($)")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                            TextField("5.00", text: $budgetCapText)
                                .textFieldStyle(.roundedBorder)
                                .frame(width: 80)
                        }
                    }
                }
            }

            if let error {
                Text(error).font(.caption).foregroundStyle(.red)
            }

            HStack {
                Spacer()
                Button("Cancel") { dismiss() }
                Button(busy ? "Starting…" : "Run benchmark (2)") { submit() }
                    .buttonStyle(.borderedProminent)
                    .disabled(busy || repo.isEmpty || task.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || budgetInvalid)
            }
        }
        .padding(20)
        .frame(width: 520)
        .onAppear {
            if repo.isEmpty || !repos.contains(repo) { repo = startingRepo }
            if budgetWorkerID.isEmpty, let first = budgetWorkers.first { budgetWorkerID = first.id }
        }
    }

    private func submit() {
        busy = true
        error = nil
        var workerID: String? = nil
        var budgetCapUsd: Double? = nil
        if useBudget {
            guard !budgetWorkerID.isEmpty else {
                error = "Select a budget-enabled machine."
                busy = false
                return
            }
            guard let cap = parsedBudgetCapUsd else {
                error = "Enter a valid positive dollar cap (e.g. 5.00)."
                busy = false
                return
            }
            workerID = budgetWorkerID
            budgetCapUsd = cap
        }
        Task {
            defer { busy = false }
            do {
                let created = try await stores.benchmarks.create(
                    repo: repo,
                    task: task.trimmingCharacters(in: .whitespacesAndNewlines),
                    targets: [
                        ReplayTarget(agent: baselineAgent, model: baselineModel.trimmingCharacters(in: .whitespaces)),
                        ReplayTarget(agent: candidateAgent, model: candidateModel.trimmingCharacters(in: .whitespaces)),
                    ],
                    workerID: workerID,
                    budgetCapUsd: budgetCapUsd
                )
                dismiss()
                stores.route = .benchmark(created.id)
            } catch {
                self.error = error.localizedDescription
            }
        }
    }
}
