import SidefleetKit
import SwiftUI

/// "What should we run?": the new-task box, or how to get a machine connected when there's none.
struct NewTaskScreen: View {
    @Environment(Stores.self) private var stores

    var body: some View {
        Group {
            if !stores.fleet.loaded {
                VStack(alignment: .leading, spacing: 24) {
                    SkeletonBar(width: 220, height: 28)
                    SkeletonBar(height: 160)
                }
                .column()
                .padding(.horizontal, 24)
                .frame(maxHeight: .infinity, alignment: .center)
            } else if stores.fleet.myOnline.isEmpty {
                NoMachinesView()
            } else if stores.fleet.showsSafetyStep || stores.onboardingPreview == .safety {
                SafetyStepView()
            } else {
                NewTaskForm(model: stores.newTask)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(SF.background)
    }
}

private struct NewTaskForm: View {
    @Bindable var model: NewTaskModel
    @Environment(Stores.self) private var stores
    @State private var height: CGFloat = 72
    @State private var focusTick = 1
    @State private var slash = SlashMenuModel()
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// No task yet (or the tour's look at that): the step strip, recent repos and ideas.
    private var firstRun: Bool { stores.fleet.runs.isEmpty || stores.onboardingPreview == .firstTask }

    private let examples = [
        "Find why the login test is flaky and fix it",
        "Summarise what changed on main this week",
        "Add a dark mode toggle to the settings page",
    ]

    private func run() {
        Task {
            if let id = await model.run() {
                model.resetFromPrefs()
                stores.open(id)
            }
        }
    }

    var body: some View {
        GeometryReader { geo in
            ScrollView {
                VStack(spacing: 12) {
                    if firstRun { StepStrip(current: .firstTask).padding(.bottom, 16) }
                    Text(model.heading)
                        .font(SF.font(28, .medium))
                        .tracking(-0.4)
                        .contentTransition(.interpolate)
                        .animation(.smooth(duration: 0.45), value: model.verb)
                        .accessibilityLabel("What should we run?")
                        .padding(.bottom, 4)
                    box(maxHeight: geo.size.height * 0.55)
                    explanation
                    safetyLine
                    statChips
                    if firstRun {
                        if stores.fleet.recentRepos.isEmpty {
                            exampleChips.padding(.top, 28)
                        } else {
                            recentRepoChips.padding(.top, 16)
                            ideaChips.padding(.top, 20)
                        }
                    }
                }
                .column()
                .padding(.horizontal, 24)
                .padding(.top, max(40, geo.size.height * 0.14))
                .padding(.bottom, 40)
            }
        }
        .modifier(DropTarget { attach($0, to: &model.images, toasts: stores.toasts) })
        .onChange(of: stores.fleet.workers) { _, _ in model.syncSelection() }
        .onChange(of: stores.fleet.added) { _, _ in model.syncSelection() }
        .onAppear {
            model.syncSelection()
            pickRecent()
        }
        .onChange(of: stores.prefs.permission) { _, _ in model.resetFromPrefs() }
        .onChange(of: stores.prefs.workspace) { _, _ in model.resetFromPrefs() }
        .focusedSceneValue(\.focusComposer) { focusTick += 1 }
        // The heading's verb moves on every few seconds until you type, then goes back to "run".
        .task(id: [model.task.isEmpty, reduceMotion]) {
            if !model.task.isEmpty { model.verb = 0; return }
            // Demo mode holds it still, so the tour's screenshots come out the same each time.
            guard !reduceMotion, !stores.isDemo else { return }
            while true {
                try? await Task.sleep(for: .seconds(2.6))
                if Task.isCancelled { return }
                model.advanceVerb()
            }
        }
        .onChange(of: model.task) { _, _ in syncSlash() }
        .onChange(of: model.repo) { _, _ in syncSlash() }
        .onChange(of: model.agent) { _, _ in syncSlash() }
        .onChange(of: model.target?.id) { _, _ in syncSlash() }
    }

    /// The menu after `/` lists what Claude Code offers on the machine the task lands on.
    private func syncSlash() {
        slash.update(text: model.task, worker: model.target?.id, repo: model.repo, enabled: model.agent == .claude, api: stores.api)
    }

    private func box(maxHeight: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ZStack(alignment: .topLeading) {
                if model.task.isEmpty {
                    EditorPlaceholder(text: "Describe the task, or type / for skills. It runs in a repo on one of your machines.", fontSize: 15, inset: CGSize(width: 16, height: 16))
                }
                MessageEditor(
                    text: $model.task, height: $height, fontSize: 15, minHeight: 72, maxHeight: maxHeight,
                    inset: NSSize(width: 16, height: 16),
                    enterSends: { stores.prefs.enterSends(.task) }, onSend: run,
                    onPasteImages: { attach($0, to: &model.images, toasts: stores.toasts) },
                    accessibility: "Task", focusTick: focusTick,
                    onKey: { slash.take($0, into: &model.task) }
                )
                .frame(height: height)
            }
            AttachmentStrip(images: $model.images).padding(.horizontal, 16).padding(.bottom, 8)
            HStack(alignment: .bottom, spacing: 8) {
                // Wraps pill by pill when the row is too narrow, like the page's flex-wrap, rather than
                // stacking every control on its own line.
                FlowRow(spacing: 2, lineSpacing: 2) {
                    AgentModelPicker(
                        agent: model.agent, model: model.model, effort: model.effort, models: model.models,
                        unavailable: { model.unavailable($0) },
                        onAgent: { model.pick(agent: $0) }, onModel: { model.pick(model: $0) }, onEffort: { model.pick(effort: $0) }
                    )
                    repoPicker
                    ComposerOptions(
                        agent: model.agent, perm: model.effectivePerm, onPerm: { model.perm = $0 },
                        defaultPerm: stores.prefs.permission(for: model.agent), defaultIso: stores.prefs.workspace,
                        machines: model.machines, machine: model.pinned?.id ?? "", onMachine: { model.pick(machine: $0) },
                        iso: model.iso, onIso: { model.iso = $0 }, failover: $model.failover
                    )
                    StartLaterPicker(value: $model.startAt)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                HStack(spacing: 8) {
                    if model.task.count > 2000 {
                        Text("\(model.task.count.formatted()) characters").font(SF.font(12)).monospacedDigit().foregroundStyle(SF.faint)
                    }
                    Button {
                        attach(ImageImport.pickFiles(), to: &model.images, toasts: stores.toasts)
                    } label: {
                        Image(systemName: "paperclip").font(.system(size: 13)).frame(width: 32, height: 32)
                    }
                    .buttonStyle(QuietButtonStyle())
                    .help("Attach images (or drop or paste them)")
                    .accessibilityLabel("Attach images")
                    if !model.task.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        Kbd(text: stores.prefs.sendKeys(.task)).help("Change which key sends in Settings").transition(.opacity)
                    }
                    Button(action: run) {
                        Image(systemName: "arrow.up")
                    }
                    .buttonStyle(RoundIconButtonStyle(size: 36))
                    .disabled(!model.canRun)
                    .accessibilityLabel("Run task")
                }
            }
            .padding(.horizontal, 10)
            .padding(.bottom, 10)
            .animation(.easeOut(duration: 0.15), value: model.task.isEmpty)
        }
        .background(SF.card, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(SF.input))
        .shadow(color: .black.opacity(0.04), radius: 3, y: 1)
        // Hangs below the box, over the lines under it.
        .overlay(alignment: .bottom) {
            SlashMenuView(menu: slash) { c in
                model.task = SlashMenuModel.completion(c)
                focusTick += 1
            }
            .alignmentGuide(.bottom) { $0[.top] - 8 }
        }
        .zIndex(1)
    }

    private var repoPicker: some View {
        let online = model.onlineRepos
        var options = model.repos.map { r in
            PickerOption(id: r, title: Format.repoLabel(r), disabledReason: online.contains(r) ? nil : "offline", mono: true,
                         icon: AnyView(ProjectIconView(repo: r, icon: stores.fleet.projects.icon(r), size: 14)))
        }
        options.append(PickerOption(id: "__new__", title: "New project…"))
        options.append(PickerOption(id: "__pick__", title: model.repos.isEmpty ? "Choose from \(Format.plural(online.count, "repo"))…" : "Add or remove repos…"))
        return PickerPill(
            options: options, selected: model.repo, width: 300, accessibility: "Repo: \(Format.repoLabel(model.repo))",
            onPick: { id in
                if id == "__pick__" {
                    stores.repoPickerOpen = true
                } else if id == "__new__" {
                    stores.newProjectOpen = true
                } else {
                    model.pick(repo: id)
                }
            }
        ) {
            HStack(spacing: 6) {
                if !model.repo.isEmpty { ProjectIconView(repo: model.repo, icon: stores.fleet.projects.icon(model.repo), size: 14) }
                Text(model.repo.isEmpty ? "Choose a repo" : Format.repoLabel(model.repo)).font(SF.mono(12.5)).lineLimit(1).truncationMode(.middle)
            }
            .frame(maxWidth: 220, alignment: .leading)
        }
    }

    @ViewBuilder private var explanation: some View {
        VStack(spacing: 2) {
            if model.repos.isEmpty {
                HStack(spacing: 4) {
                    if model.onlineRepos.isEmpty {
                        Text("No git checkouts on your machines yet.")
                        Button("Start a new project") { stores.newProjectOpen = true }
                            .buttonStyle(.plain)
                            .foregroundStyle(SF.ink)
                            .underline()
                        Text("or clone one.")
                    } else {
                        Text("Your machines have \(model.onlineRepos.count) git checkouts.")
                        Button("Choose the ones you work on") { stores.repoPickerOpen = true }
                            .buttonStyle(.plain)
                            .foregroundStyle(SF.ink)
                            .underline()
                        Text(", or")
                        Button("start a new project") { stores.newProjectOpen = true }
                            .buttonStyle(.plain)
                            .foregroundStyle(SF.ink)
                            .underline()
                    }
                }
            } else {
                LiveText(every: 30) { now in
                    VStack(spacing: 2) {
                        ForEach(Array(model.explanation(now: now).enumerated()), id: \.offset) { _, line in
                            line.reduce(Text("")) { text, part in
                                text + Text(part.text).foregroundColor(part.tone == .strong ? SF.ink : part.tone == .warning ? SF.errInk : SF.muted)
                            }
                            .multilineTextAlignment(.center)
                            .fixedSize(horizontal: false, vertical: true)
                        }
                        if let suspended = model.suspended {
                            if stores.fleet.isOwner {
                                Button("Reactivate") {
                                    Task { await stores.fleet.reactivate(agentID: suspended.agent.id, name: suspended.agent.name) }
                                }
                                .buttonStyle(.plain)
                                .foregroundStyle(SF.ink)
                                .underline()
                            } else {
                                Button("See why") { stores.route = .control(.agent(suspended.agent.id)) }
                                    .buttonStyle(.plain)
                                    .foregroundStyle(SF.ink)
                                    .underline()
                            }
                        }
                    }
                }
            }
        }
        .font(SF.font(12))
        .foregroundStyle(SF.muted)
        .frame(minHeight: 20)
    }

    /// What a task may do under the org's enforcement mode; nothing when it's off.
    @ViewBuilder private var safetyLine: some View {
        if let summary = stores.fleet.enforcement.summary {
            HStack(spacing: 8) {
                (Text(summary.lead).font(SF.font(12.5, .semibold)) + Text(" " + summary.rest))
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                if stores.fleet.isOwner {
                    Menu("Change") {
                        ForEach(EnforcementMode.choices) { mode in
                            Button {
                                Task { await stores.fleet.setEnforcement(mode) }
                            } label: {
                                if mode == stores.fleet.enforcement {
                                    Label(mode.title, systemImage: "checkmark")
                                } else {
                                    Text(mode.title)
                                }
                            }
                        }
                    }
                    .menuStyle(.borderlessButton)
                    .fixedSize()
                    .help("How careful agents must be: change it for the whole org")
                }
            }
            .font(SF.font(12.5))
            .foregroundStyle(SF.ink)
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(SF.fill, in: Capsule())
            .accessibilityElement(children: .contain)
        }
    }

    @ViewBuilder private var statChips: some View {
        if let s = model.stats {
            HStack(spacing: 6) {
                StatChip(symbol: "cpu", text: "\(Int(s.cpuPercent.rounded()))% of \(s.cpuCores) cores", help: "CPU busy, \(s.cpuCores) cores")
                StatChip(symbol: "memorychip", text: String(format: "%.1f / %.0f GB", s.memUsedMB / 1024, s.memTotalMB / 1024), help: "Memory in use")
                StatChip(symbol: "internaldrive", text: "\(Int(s.diskFreeGB.rounded()).formatted()) GB free", help: "Free disk where the repos live")
            }
        }
    }

    /// First run: start in the repo you committed to most recently.
    private func pickRecent() {
        let recent = stores.fleet.recentRepos
        guard firstRun, let newest = recent.first, !recent.contains(model.repo) else { return }
        model.compose(in: newest)
    }

    /// "Repos you committed to this month", the chosen one filled.
    private var recentRepoChips: some View {
        VStack(spacing: 8) {
            HStack(spacing: 6) {
                Text("Repos you committed to this month")
                Button("Change") { stores.repoPickerOpen = true }.buttonStyle(.plain).underline()
            }
            .font(SF.font(12.5))
            .foregroundStyle(SF.muted)
            HStack(spacing: 6) {
                ForEach(stores.fleet.recentRepos.prefix(6), id: \.self) { r in
                    let on = r == model.repo
                    Button {
                        model.compose(in: r)
                    } label: {
                        Text(Onboarding.shortName(r)).font(SF.mono(12))
                            .foregroundStyle(on ? SF.inkInverse : SF.ink)
                            .padding(.horizontal, 10).frame(height: 24)
                            .background(on ? SF.ink : SF.card, in: Capsule())
                            .overlay(Capsule().strokeBorder(on ? Color.clear : SF.border))
                    }
                    .buttonStyle(.plain)
                    .help(Format.repoLabel(r))
                    .accessibilityAddTraits(on ? [.isSelected] : [])
                }
            }
        }
    }

    /// "Ideas for <repo>", and one that shows a policy at work.
    private var ideaChips: some View {
        VStack(spacing: 10) {
            Text("Ideas for \(Onboarding.shortName(model.repo))").font(SF.font(12.5)).foregroundStyle(SF.muted)
            VStack(spacing: 8) {
                ForEach(Onboarding.ideas(for: model.repo, mode: stores.fleet.enforcement)) { idea in
                    Button {
                        model.task = idea.task
                        focusTick += 1
                    } label: {
                        Text(idea.text).font(SF.font(13)).foregroundStyle(SF.muted).padding(.horizontal, 12).padding(.vertical, 6)
                            .overlay(Capsule().strokeBorder(SF.border, style: StrokeStyle(lineWidth: 1, dash: idea.policyDemo ? [4, 3] : [])))
                            .hoverBackground(cornerRadius: 16)
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    private var exampleChips: some View {
        VStack(spacing: 8) {
            ForEach(examples, id: \.self) { ex in
                Button {
                    model.task = ex
                    focusTick += 1
                } label: {
                    Text(ex).font(SF.font(13)).foregroundStyle(SF.muted).padding(.horizontal, 12).padding(.vertical, 6)
                        .overlay(Capsule().strokeBorder(SF.border))
                        .hoverBackground(cornerRadius: 16)
                }
                .buttonStyle(.plain)
            }
        }
    }
}

struct StatChip: View {
    var symbol: String
    var text: String
    var help: String

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: symbol).font(.system(size: 11))
            Text(text).monospacedDigit()
        }
        .font(SF.font(12))
        .foregroundStyle(SF.muted)
        .padding(.horizontal, 10)
        .frame(height: 24)
        .background(SF.card, in: Capsule())
        .overlay(Capsule().strokeBorder(SF.border))
        .help(help)
    }
}

private struct NoMachinesView: View {
    @Environment(Stores.self) private var stores

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 32) {
                if stores.fleet.mine.isEmpty {
                    VStack(alignment: .leading, spacing: 12) {
                        Text("Put your first machine to work").font(SF.font(28, .medium)).tracking(-0.4)
                        Text("Sidefleet runs tasks with the coding agents already set up on your own machines and streams what they do back here. It takes a couple of minutes.")
                            .font(SF.font(15)).lineSpacing(4).foregroundStyle(SF.muted)
                        if stores.fleet.multi {
                            Text("Your teammates' machines only run their own tasks, so connect one of yours to take on work.")
                                .font(SF.font(13)).lineSpacing(3).foregroundStyle(SF.muted)
                        }
                    }
                } else {
                    VStack(alignment: .leading, spacing: 12) {
                        Text("Your machines are offline").font(SF.font(28, .medium)).tracking(-0.4)
                        Text("\(stores.fleet.mine.map(\.displayName).joined(separator: ", ")) \(stores.fleet.mine.count == 1 ? "has" : "have") stopped checking in. Run `sidefleet status` there, or connect another machine below.")
                            .font(SF.font(15)).lineSpacing(4).foregroundStyle(SF.muted)
                    }
                }
                if stores.fleet.mine.isEmpty {
                    // First run: the steps from signing in to the first task.
                    OnboardingSteps()
                } else {
                    AddMachineSteps().padding(20).card(cornerRadius: 18)
                    HStack(spacing: 8) {
                        StatusDot(status: .waiting)
                        Text("Waiting for a machine to check in. This page updates by itself.").font(SF.font(13)).foregroundStyle(SF.muted)
                    }
                }
            }
            .frame(maxWidth: 588, alignment: .leading)
            .frame(maxWidth: .infinity)
            .padding(.horizontal, 24)
            .padding(.vertical, 72)
        }
    }
}
