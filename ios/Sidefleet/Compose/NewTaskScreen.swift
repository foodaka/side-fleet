import SidefleetKit
import SwiftUI

/// "What should we run?": write it, check where it goes, send it. Everything sits within a thumb's reach
/// above the keyboard.
struct NewTaskScreen: View {
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Group {
                if !stores.fleet.loaded {
                    ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if stores.fleet.myOnline.isEmpty {
                    NoMachines()
                } else {
                    NewTaskForm(model: stores.newTask)
                }
            }
            .background(SF.background.ignoresSafeArea())
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close", systemImage: "xmark") { dismiss() }.accessibilityIdentifier("close-compose") } }
            .navigationBarTitleDisplayMode(.inline)
        }
        .presentationDragIndicator(.hidden)
    }

    private struct NoMachines: View {
        @Environment(Stores.self) private var stores

        var body: some View {
            let mine = stores.fleet.mine
            ContentUnavailableView {
                Label(mine.isEmpty ? "No machine to run it on" : "Your machines are offline", systemImage: "desktopcomputer.trianglebadge.exclamationmark")
            } description: {
                Text(mine.isEmpty
                    ? "Tasks run with the coding agents on your own machines. Connect one, and it can start right away."
                    : "\(mine.map(\.displayName).formatted(.list(type: .and))) stopped checking in. Wake \(mine.count == 1 ? "it" : "one") up, or run `sidefleet status` there. This page updates by itself.")
            } actions: {
                Button(mine.isEmpty ? "Connect a machine" : "See machines") {
                    stores.composing = false
                    stores.tab = .machines
                    stores.machinesPath = []
                }
                .buttonStyle(PrimaryButtonStyle())
            }
        }
    }
}

private struct NewTaskForm: View {
    @Bindable var model: NewTaskModel
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @FocusState private var focused: Bool
    @State private var slash = SlashMenuModel()
    @State private var picking: Picking?
    @State private var attaching = false

    private enum Picking: String, Identifiable { case repo, agent, options, later; var id: String { rawValue } }

    private var fleet: FleetStore { stores.fleet }
    private var empty: Bool { model.task.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    private func run() {
        guard model.canRun, !attaching else { return }
        Haptics.tap()
        focused = false
        Task {
            if let id = await model.run() {
                Haptics.success()
                model.resetFromPrefs()
                stores.drafts[DraftStore.newTask] = ""
                stores.jump(to: id)
                // The moment it's clear why: something is running, and you may put the phone away.
                stores.offerNotifications()
            }
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                Text(model.heading)
                    .font(.title.weight(.semibold))
                    .foregroundStyle(SF.ink)
                    .contentTransition(.interpolate)
                    .animation(.smooth(duration: 0.45), value: model.verb)
                    .accessibilityLabel("What should we run?")
                    .accessibilityAddTraits(.isHeader)
                TextField("Describe the task, or type / for skills", text: $model.task, axis: .vertical)
                    .font(.title3)
                    .lineLimit(2...)
                    .focused($focused)
                    .accessibilityLabel("Task")
                    .accessibilityIdentifier("task")
                AttachmentStrip(images: $model.images)
                if empty, model.images.isEmpty { ideas }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 20)
            .padding(.top, 8)
            .padding(.bottom, 24)
        }
        .scrollDismissesKeyboard(.interactively)
        .safeAreaInset(edge: .bottom, spacing: 0) { bar }
        .toolbar { ToolbarItem(placement: .principal) { repoButton } }
        .onAppear {
            model.syncSelection()
            focused = true
        }
        .onChange(of: fleet.workers) { _, _ in model.syncSelection() }
        .onChange(of: fleet.added) { _, _ in model.syncSelection() }
        .onChange(of: model.task) { _, t in
            stores.drafts[DraftStore.newTask] = t
            syncSlash()
        }
        .onChange(of: model.repo) { _, _ in syncSlash() }
        .onChange(of: model.agent) { _, _ in syncSlash() }
        // The heading's verb moves on every few seconds until you type, then goes back to "run".
        .task(id: [empty, reduceMotion]) {
            guard empty, !reduceMotion, !stores.isDemo else { return model.verb = 0 }
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(2.6))
                if !Task.isCancelled { model.advanceVerb() }
            }
        }
        .sheet(item: $picking) { p in
            switch p {
            case .repo:
                RepoSheet(value: model.repo, repos: Array(Set(model.repos + fleet.myRepos)), online: model.onlineRepos) { model.compose(in: $0) }
            case .agent:
                AgentSheet(agent: model.agent, model: model.model, effort: model.effort, models: model.models, unavailable: { model.unavailable($0) },
                           onAgent: { model.pick(agent: $0) }, onModel: { model.pick(model: $0) }, onEffort: { model.pick(effort: $0) })
            case .options: TaskOptionsSheet(model: model)
            case .later: StartLaterSheet(value: $model.startAt)
            }
        }
    }

    private func syncSlash() {
        slash.update(text: model.task, worker: model.target?.id, repo: model.repo, enabled: model.agent == .claude, api: stores.api)
    }

    private var repoButton: some View {
        Button { picking = .repo } label: {
            HStack(spacing: 6) {
                if model.repo.isEmpty {
                    Text("Choose a repo")
                } else {
                    ProjectIconView(repo: model.repo, icon: fleet.projects.icon(model.repo), size: 18, relativeTo: .subheadline)
                    Text(ProjectIcon.name(model.repo))
                }
                Image(systemName: "chevron.down").font(.system(size: 9, weight: .bold)).opacity(0.45)
            }
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(SF.ink)
            .lineLimit(1)
            .padding(.horizontal, 12)
            .frame(minHeight: 36)
            .contentShape(Capsule())
        }
        .accessibilityLabel("Repo: \(Format.repoLabel(model.repo))")
        .accessibilityIdentifier("repo")
    }

    /// Where to start when the box is empty.
    private var ideas: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Onboarding.ideas(for: model.repo.isEmpty ? "your repo" : model.repo, mode: fleet.enforcement).filter { fleet.newHere || !$0.policyDemo }) { idea in
                Button {
                    Haptics.select()
                    model.task = idea.task
                    focused = true
                } label: {
                    Text(idea.text).font(.subheadline).foregroundStyle(SF.muted).multilineTextAlignment(.leading).padding(.horizontal, 14).padding(.vertical, 10)
                        .background(SF.fill.opacity(0.7), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                }
                .buttonStyle(.plain)
            }
        }
        .padding(.top, 4)
    }

    // MARK: The bar over the keyboard

    private var bar: some View {
        VStack(alignment: .leading, spacing: 8) {
            if slash.isOpen { SlashSuggestions(menu: slash) { model.task = SlashMenuModel.completion($0) }.padding(.horizontal, 10) }
            hints
            HStack(spacing: 0) {
                AttachMenu(images: $model.images, loading: $attaching)
                ScrollView(.horizontal) {
                    HStack(spacing: 6) {
                        ChoicePill(accessibility: "Agent and model") { picking = .agent } label: {
                            AgentIcon(agent: model.agent, size: 13)
                            Text(Format.pickerModelName(model.model, models: model.models) + (model.effort.isEmpty ? "" : " · \(Format.effortName(agent: model.agent, effort: model.effort))"))
                        }
                        ChoicePill(accessibility: "Machine, permissions and workspace") { picking = .options } label: {
                            Image(systemName: "slider.horizontal.3").font(.caption)
                            if !optionsSummary.isEmpty { Text(optionsSummary) }
                        }
                        .accessibilityIdentifier("options")
                        ChoicePill(accessibility: "Start later") { picking = .later } label: {
                            Image(systemName: "alarm").font(.caption)
                            if let at = model.startAt { Text(Format.startTime(at, now: fleet.now)).monospacedDigit() }
                        }
                    }
                    .padding(.horizontal, 2)
                }
                .scrollIndicators(.hidden)
                .mask(LinearGradient(stops: [.init(color: .black, location: 0), .init(color: .black, location: 0.94), .init(color: .clear, location: 1)], startPoint: .leading, endPoint: .trailing))
                Button(action: run) {
                    if model.busy { ProgressView().tint(SF.inkInverse).controlSize(.small) } else { Image(systemName: "arrow.up") }
                }
                .buttonStyle(RoundIconButtonStyle())
                .disabled(!model.canRun || attaching)
                .keyboardShortcut(.return, modifiers: .command)
                .accessibilityLabel("Run task")
                .accessibilityIdentifier("run")
            }
            .floating(in: Capsule())
            .padding(.horizontal, 10)
        }
        .padding(.bottom, 8)
        .animation(.snappy(duration: 0.2), value: slash.isOpen)
    }

    /// What isn't at its default, so nothing surprising is hidden behind an icon.
    private var optionsSummary: String {
        [model.machines.count > 1 ? model.pinned?.displayName : nil,
         model.effectivePerm != stores.prefs.permission(for: model.agent) ? Format.permName(model.effectivePerm) : nil,
         model.iso != stores.prefs.workspace ? Format.workspaces.first { $0.id == model.iso }?.name : nil,
         model.iso == "worktree" && model.failover ? "Moves if it drops" : nil].compactMap { $0 }.joined(separator: " · ")
    }

    @ViewBuilder private var hints: some View {
        let lines = model.repos.isEmpty ? [[HintPart(model.onlineRepos.isEmpty ? "No git checkouts on your machines yet." : "Choose the repo this is about.")]] : model.explanation(now: fleet.now)
        let full = [model.memoryFull, model.diskFull].compactMap { $0 }
        if !lines.isEmpty || !full.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                    line.reduce(Text("")) { t, p in
                        t + Text(p.text).foregroundStyle(p.tone == .strong ? SF.ink : p.tone == .warning ? SF.errInk : SF.muted)
                    }
                }
                ForEach(full, id: \.self) { Text($0).foregroundStyle(SF.queueInk) }
                if let s = model.suspended, fleet.isOwner {
                    Button("Reactivate") { Task { await fleet.reactivate(agentID: s.agent.id, name: s.agent.name) } }.fontWeight(.semibold)
                }
            }
            .font(.footnote)
            .padding(.horizontal, 22)
        }
    }
}
