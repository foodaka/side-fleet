import SidefleetKit
import SwiftUI

/// Several past tasks replayed on other models, with one answer per model.
struct BenchmarkBatchScreen: View {
    @Environment(Stores.self) private var stores
    let batchID: String

    @State private var busy = false
    @State private var attempt = 0

    private var store: BenchmarksStore { stores.benchmarks }
    private var batch: BenchmarkBatch? { store.batch.flatMap { $0.id == batchID ? $0 : nil } }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                toolbar
                if let batch {
                    if let error = store.batchError {
                        Text("Couldn't refresh: \(error)").font(.callout).foregroundStyle(.red)
                    }
                    header(batch)
                    ForEach(Array(BatchStanding.ranked(batch.standings).enumerated()), id: \.offset) { standing($0.element) }
                    tasks(batch)
                    Text("\"Holds up\" means it shipped at least as many tasks as your originals, and at least half. That's a small sample from one judge, so read a few diffs before you switch. Costs are at API prices: on a flat plan, a cheaper model saves usage limits, not dollars.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                } else if let error = store.batchError {
                    Text(error).foregroundStyle(.red)
                    Button("Try again") { attempt += 1 }
                } else {
                    ProgressView()
                }
            }
            .padding(24)
            .frame(maxWidth: 960, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .task(id: "\(batchID) \(attempt)") {
            await store.loadBatch(id: batchID)
            // Keep looking while it runs. One that never loaded waits for "Try again".
            while !Task.isCancelled, batch?.active == true {
                try? await Task.sleep(for: .seconds(5))
                if !Task.isCancelled { await store.loadBatch(id: batchID) }
            }
        }
    }

    private var toolbar: some View {
        HStack {
            Button {
                stores.route = .benchmarks
            } label: {
                Label("All benchmarks", systemImage: "chevron.left")
            }
            .buttonStyle(.borderless)
            Spacer()
            if batch?.active == true {
                Button("Stop all", systemImage: "stop.fill") { act { try await store.stopBatch(id: batchID) } }
                    .disabled(busy)
            }
            Button(role: .destructive) {
                act {
                    try await store.deleteBatch(id: batchID)
                    stores.route = .benchmarks
                }
            } label: {
                Image(systemName: "trash")
            }
            .disabled(busy || batch == nil)
            .help(batch?.active == true ? "Stop and remove" : "Remove")
            .accessibilityLabel("Remove this replay")
        }
    }

    private func header(_ batch: BenchmarkBatch) -> some View {
        let n = batch.benchmarks.count
        return VStack(alignment: .leading, spacing: 6) {
            Text("\(n) past task\(n == 1 ? "" : "s"), replayed")
                .font(.title2.weight(.semibold))
            Text(batch.repos.map { Format.repoLabel($0) }.joined(separator: ", ")
                + (batch.active ? " · \(batch.finishedTasks) of \(n) tasks finished" : ""))
                .font(.caption)
                .foregroundStyle(.secondary)
            if let judge = batch.judge {
                Label {
                    Text("Judged by ") + Text(Format.agentModel(judge.agent, judge.model)).foregroundStyle(.primary)
                        + Text(", your originals included. It isn't told who did the work.")
                } icon: {
                    Image(systemName: "checkmark.seal")
                }
                .font(.caption)
                .foregroundStyle(.secondary)
            }
        }
    }

    private func standing(_ s: BatchStanding) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                AgentIcon(agent: s.agent, size: 18)
                Text(name(s.agent, s.model)).font(.headline)
                if let effort = s.effort { Text(effort).font(.caption).foregroundStyle(.secondary) }
                Spacer()
                Text(s.outcome.label)
                    .font(.caption.weight(.medium))
                    .foregroundStyle(tint(s.outcome))
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(tint(s.outcome).opacity(0.12), in: Capsule())
            }
            Text(s.answer)
            HStack(spacing: 18) {
                if let cost = s.costChange {
                    Text("\(cost) (\(UsageFormat.usd(s.costUsd)) vs \(UsageFormat.usd(s.originalCostUsd)), estimated)")
                }
                if let time = s.timeChange { Text(time) }
            }
            .font(.caption.monospacedDigit())
            .foregroundStyle(.secondary)
            if let note = s.footnote, s.outcome != .running {
                Text(note).font(.caption).foregroundStyle(.secondary)
            }
            if s.outcome != .running {
                Button("Use for new tasks") { use(s) }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(14)
        .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: 10))
    }

    private func tasks(_ batch: BenchmarkBatch) -> some View {
        let candidates = (batch.benchmarks.first?.entries ?? []).filter { !$0.isBaseline }
        return Grid(alignment: .leading, horizontalSpacing: 18, verticalSpacing: 9) {
            GridRow {
                Text("Task").frame(maxWidth: .infinity, alignment: .leading)
                Text("Original")
                ForEach(candidates, id: \.position) { c in
                    Text(name(c.agent, c.model)).frame(maxWidth: 150, alignment: .leading)
                }
            }
            .font(.caption)
            .foregroundStyle(.secondary)
            ForEach(batch.benchmarks) { b in
                Divider()
                GridRow {
                    Button(b.title ?? b.task) { stores.route = .benchmark(b.id) }
                        .buttonStyle(.plain)
                        .lineLimit(2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    verdict(b.baseline)
                    ForEach(candidates, id: \.position) { c in
                        verdict(b.entries.first { !$0.isBaseline && $0.position == c.position })
                    }
                }
            }
        }
        .padding(14)
        .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 12))
    }

    private func verdict(_ e: BenchmarkEntry?) -> some View {
        let (text, color): (String, Color) = {
            guard let e else { return ("–", .secondary) }
            if e.isActive { return (e.status == .succeeded ? "Reviewing" : e.status == .running ? "Running" : "Queued", .secondary) }
            if e.leftOut != nil { return ("Left out", .secondary) }
            if let v = e.verdict, ["ship", "fix", "start_over"].contains(v.verdict) {
                return (v.label, v.verdict == "ship" ? .green : v.verdict == "fix" ? .orange : .red)
            }
            switch e.status {
            case .failed: return ("Failed", .red)
            case .stopped: return ("Stopped", .secondary)
            default: return ("Not judged", .secondary)
            }
        }()
        return Text(text).font(.caption.weight(.medium)).foregroundStyle(color).fixedSize().help(e?.leftOut ?? "")
    }

    private func name(_ agent: AgentID, _ model: String) -> String { model.isEmpty ? Format.agentName(agent) : model }

    private func tint(_ o: BatchStanding.Outcome) -> Color {
        switch o {
        case .holdsUp: .green
        case .fallsShort: .orange
        case .tooFew, .running: .secondary
        }
    }

    private func use(_ s: BatchStanding) {
        stores.newTask.pick(agent: s.agent)
        stores.newTask.pick(model: s.model)
        stores.newTask.pick(effort: s.effort ?? "")
        stores.toasts.show("New tasks start with \(name(s.agent, s.model))")
        stores.route = .newTask
    }

    private func act(_ work: @escaping () async throws -> Void) {
        busy = true
        Task {
            defer { busy = false }
            do { try await work() } catch { stores.toasts.show(error.localizedDescription) }
        }
    }
}

/// "Replay last 10": pick a repo and the past tasks in it, and the model to try on them.
struct BatchReplaySheet: View {
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss

    @State private var repo = ""
    @State private var tasks: [ReplayableTask]?
    @State private var skipped = Set<String>()
    @State private var agent: AgentID = .opencode
    @State private var model = ""
    @State private var busy = false
    @State private var error: String?

    /// Offline machines count too: a replay waits until its machine is back.
    private var repos: [String] {
        Set(stores.fleet.mine.flatMap { $0.capabilities.repos.map(\.key) }).sorted()
    }

    private var chosen: [ReplayableTask] {
        (tasks ?? []).filter { !skipped.contains($0.id) && $0.agents.contains(agent) }
    }

    private var offline: [String] {
        let online = Set(stores.fleet.mine.filter(\.online).map(\.id))
        return Set(chosen.filter { !online.contains($0.workerId) }.map(\.machine)).sorted()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Replay your last 10 tasks").font(.title3.weight(.semibold))
            Text("See how many another model would have shipped, judged against what you got the first time.")
                .font(.callout)
                .foregroundStyle(.secondary)

            RepoMenuPill(value: repo, repos: repos, maxLabelWidth: 300, onPick: { repo = $0 })
                .overlay(Capsule().stroke(SF.border))

            taskList

            HStack {
                Text("Replay on").font(.caption.weight(.medium))
                Picker("Agent", selection: $agent) {
                    ForEach(AgentID.allCases) { a in Text(Format.agentName(a)).tag(a) }
                }
                .labelsHidden()
                .frame(width: 140)
                TextField(agent == .opencode ? "Model (e.g. openrouter/deepseek/deepseek-v3)" : agent == .claude ? "Model (empty for sonnet)" : "Model (empty for the default)", text: $model)
                    .textFieldStyle(.roundedBorder)
            }

            Text("Starts \(chosen.count) replays and up to \(chosen.count * 2) reviews on your own accounts. Your other tasks go first. Replays are told not to push, open pull requests or deploy."
                + (!chosen.isEmpty && chosen.count < 5 ? " It takes at least 5 tasks for an answer." : ""))
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

            if !offline.isEmpty {
                Text("\(offline.joined(separator: ", ")) \(offline.count == 1 ? "is" : "are") offline, so those wait until it's back.")
                    .font(.caption)
            }

            if let error { Text(error).font(.caption).foregroundStyle(.red) }

            HStack {
                Spacer()
                Button("Cancel") { dismiss() }
                Button(busy ? "Starting…" : "Replay \(chosen.count) task\(chosen.count == 1 ? "" : "s")") { start() }
                    .buttonStyle(.borderedProminent)
                    .disabled(busy || chosen.isEmpty || (agent == .opencode && model.trimmingCharacters(in: .whitespaces).isEmpty))
            }
        }
        .padding(20)
        .frame(width: 540)
        .onAppear {
            if repo.isEmpty { repo = repos.contains(stores.newTask.repo) ? stores.newTask.repo : repos.first ?? "" }
        }
        .task(id: repo) { await load() }
    }

    @ViewBuilder
    private var taskList: some View {
        if let tasks, tasks.isEmpty {
            Text("No past tasks here can be replayed fairly yet. A task counts when it was a single message, worked in its own worktree and changed files.")
                .font(.callout)
                .foregroundStyle(.secondary)
                .padding(.vertical, 16)
        } else if let tasks {
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(tasks) { t in
                        let runs = t.agents.contains(agent)
                        Toggle(isOn: Binding(get: { runs && !skipped.contains(t.id) }, set: { on in
                            if on { skipped.remove(t.id) } else { skipped.insert(t.id) }
                        })) {
                            VStack(alignment: .leading, spacing: 1) {
                                Text(t.title).lineLimit(1)
                                Text(runs ? (t.model.isEmpty ? Format.agentName(t.agent) : t.model) : "\(Format.agentName(agent)) isn't on \(t.machine)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .disabled(!runs)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(10)
            }
            .frame(height: 200)
            .overlay(RoundedRectangle(cornerRadius: 6).stroke(.separator))
        } else if repo.isEmpty {
            Text(repos.isEmpty ? "Connect a machine first. Replays run on your own machines." : "Choose a repo to see your past tasks in it.")
                .font(.callout)
                .foregroundStyle(.secondary)
                .padding(.vertical, 16)
        } else if error == nil {
            ProgressView().frame(maxWidth: .infinity, minHeight: 120)
        }
    }

    private func load() async {
        guard !repo.isEmpty else { return }
        tasks = nil
        skipped = []
        error = nil
        do {
            let found = try await stores.benchmarks.replayable(repo: repo)
            if !Task.isCancelled { tasks = found }
        } catch {
            if !Task.isCancelled { self.error = error.localizedDescription }
        }
    }

    private func start() {
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                let typed = model.trimmingCharacters(in: .whitespaces)
                let target = ReplayTarget(agent: agent, model: typed.isEmpty ? Format.defaultModel(agent) : typed)
                let batch = try await stores.benchmarks.replayBatch(runIDs: chosen.map(\.id), targets: [target])
                dismiss()
                stores.route = .benchmarkBatch(batch.id)
            } catch {
                self.error = error.localizedDescription
            }
        }
    }
}
