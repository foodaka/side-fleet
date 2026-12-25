import SidefleetKit
import SwiftUI

/// A choice with a line saying what it means, and a tick on the one that's chosen.
struct ChoiceRow<Icon: View>: View {
    var title: String
    var hint: String?
    var selected: Bool
    var mono = false
    var disabledReason: String?
    var action: () -> Void
    @ViewBuilder var icon: () -> Icon

    init(_ title: String, hint: String? = nil, selected: Bool, mono: Bool = false, disabledReason: String? = nil, action: @escaping () -> Void, @ViewBuilder icon: @escaping () -> Icon) {
        self.title = title
        self.hint = hint
        self.selected = selected
        self.mono = mono
        self.disabledReason = disabledReason
        self.action = action
        self.icon = icon
    }

    var body: some View {
        Button {
            Haptics.select()
            action()
        } label: {
            HStack(spacing: 12) {
                icon()
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(mono ? .mono(.subheadline) : .body).foregroundStyle(SF.ink).lineLimit(mono ? 1 : nil).truncationMode(.middle)
                    if let line = disabledReason ?? hint { Text(line).font(.footnote).foregroundStyle(SF.muted) }
                }
                .multilineTextAlignment(.leading)
                Spacer(minLength: 4)
                if selected { Image(systemName: "checkmark").font(.body.weight(.semibold)).foregroundStyle(SF.ink) }
            }
            .contentShape(Rectangle())
            .opacity(disabledReason == nil ? 1 : 0.45)
        }
        .disabled(disabledReason != nil)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

extension ChoiceRow where Icon == EmptyView {
    init(_ title: String, hint: String? = nil, selected: Bool, mono: Bool = false, disabledReason: String? = nil, action: @escaping () -> Void) {
        self.init(title, hint: hint, selected: selected, mono: mono, disabledReason: disabledReason, action: action) { EmptyView() }
    }
}

// MARK: Agent, model and effort

/// The agent, then the model control that suits it: Claude's aliases, the machine's Codex or Antigravity
/// models, or a search over opencode's; then how hard it thinks.
struct AgentPicker: View {
    var agent: AgentID
    var model: String
    var effort: String
    /// Models the target machines offer for the agent; for Claude, what its aliases run.
    var models: [String]
    var unavailable: (AgentID) -> String?
    var onAgent: (AgentID) -> Void
    var onModel: (String) -> Void
    var onEffort: (String) -> Void
    @State private var query = ""

    private var typed: String { query.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var searchable: Bool { agent != .claude && (models.count > 8 || agent == .opencode) }

    var body: some View {
        List {
            if typed.isEmpty {
                Section("Agent") {
                    ForEach(Format.agents) { a in
                        ChoiceRow(a.name, hint: a.hint, selected: a.id == agent, disabledReason: unavailable(a.id), action: { withAnimation(.snappy) { onAgent(a.id) } }) {
                            AgentIcon(agent: a.id, size: 20, relativeTo: .body).foregroundStyle(SF.ink).frame(width: 26)
                        }
                    }
                }
            }
            Section("Model") { modelRows }
            let efforts = Format.efforts(agent)
            if !efforts.isEmpty, typed.isEmpty {
                Section("Reasoning") {
                    ChoiceRow("Default", hint: "Whatever \(Format.agentName(agent)) uses on that machine", selected: effort.isEmpty) { onEffort("") }
                    ForEach(efforts) { e in ChoiceRow(e.name, hint: e.hint, selected: effort == e.id) { onEffort(e.id) } }
                }
            }
        }
        .ground()
        .navigationTitle("Agent and model")
        .navigationBarTitleDisplayMode(.inline)
        .modifier(SearchIf(on: searchable, text: $query, prompt: models.isEmpty ? "Type a model id" : "Search \(Format.plural(models.count, "model"))"))
    }

    @ViewBuilder private var modelRows: some View {
        if agent == .claude {
            ForEach(Format.models) { m in ChoiceRow(Format.pickerModelName(m.id, models: models), hint: m.hint, selected: model == m.id) { onModel(m.id) } }
        } else {
            if typed.isEmpty { ChoiceRow("Default model", hint: "Whatever \(Format.agentName(agent)) uses on that machine", selected: model.isEmpty) { onModel("") } }
            let shown = Format.searchModels(models + (model.isEmpty || models.contains(model) ? [] : [model]), query: query)
            ForEach(shown, id: \.self) { m in ChoiceRow(m, selected: model == m, mono: true) { onModel(m) } }
            // A model the machines didn't list (a new one, a local server): use it as typed.
            if !typed.isEmpty, !shown.contains(typed), Format.modelValid(agent: agent, model: typed) {
                ChoiceRow("Use \(typed)", hint: models.isEmpty ? "Any model the machine is set up for" : "Not one the machines listed", selected: false) { onModel(typed) }
            }
        }
    }
}

private struct SearchIf: ViewModifier {
    var on: Bool
    @Binding var text: String
    var prompt: String

    func body(content: Content) -> some View {
        if on {
            content.searchable(text: $text, placement: .navigationBarDrawer(displayMode: .always), prompt: prompt).textInputAutocapitalization(.never).autocorrectionDisabled()
        } else {
            content
        }
    }
}

struct AgentSheet: View {
    var agent: AgentID
    var model: String
    var effort: String
    var models: [String]
    var unavailable: (AgentID) -> String?
    var onAgent: (AgentID) -> Void
    var onModel: (String) -> Void
    var onEffort: (String) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            AgentPicker(agent: agent, model: model, effort: effort, models: models, unavailable: unavailable, onAgent: onAgent, onModel: onModel, onEffort: onEffort)
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }
}

/// What the agent may do without asking.
struct PermissionSheet: View {
    var agent: AgentID
    var selected: String
    /// The reply box: the previous message's mode, offered as "Same permissions".
    var sameAs: String?
    var onPick: (String) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                ChoiceRow("Same permissions", hint: sameAs.map { "\(Format.permName($0)), as the last message" }, selected: selected.isEmpty) { pick("") }
                ForEach(Format.perms(for: agent)) { p in ChoiceRow(p.name, hint: Format.permHint(p.id, agent: agent), selected: selected == p.id) { pick(p.id) } }
            }
            .ground()
            .navigationTitle("Permissions")
            .navigationBarTitleDisplayMode(.inline)
        }
        .presentationDetents([.medium])
        .presentationDragIndicator(.visible)
    }

    private func pick(_ id: String) {
        onPick(id)
        dismiss()
    }
}

/// The task's less-used settings: machine, permissions, workspace and failover. For this task only.
struct TaskOptionsSheet: View {
    @Bindable var model: NewTaskModel
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                if model.machines.count > 1 {
                    Section("Machine") {
                        ChoiceRow("Any machine", hint: "The first one with a free slot", selected: model.pinned == nil) { model.pick(machine: "") }
                        ForEach(model.machines) { w in
                            ChoiceRow(w.displayName, hint: w.capabilities.slots.map { "\($0.active) of \(Format.plural($0.parallel, "slot")) busy" }, selected: model.pinned?.id == w.id) { model.pick(machine: w.id) }
                        }
                    }
                }
                Section("Permissions") {
                    ForEach(Format.perms(for: model.agent)) { p in
                        ChoiceRow(p.name, hint: Format.permHint(p.id, agent: model.agent), selected: model.effectivePerm == p.id) { model.perm = p.id }
                    }
                }
                Section {
                    ForEach(Format.workspaces) { w in ChoiceRow(w.name, hint: w.hint, selected: model.iso == w.id) { withAnimation(.snappy) { model.iso = w.id } } }
                } header: {
                    Text("Workspace")
                }
                if model.iso == "worktree" {
                    Section {
                        Toggle("Move if it drops", isOn: $model.failover).tint(SF.ok)
                    } footer: {
                        Text("Pushes checkpoints of the task’s branch to origin, so another machine can take over.\n\nChanges here are for this task only. Your defaults are in Settings.")
                    }
                }
            }
            .ground()
            .navigationTitle("Options")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }
}

/// Start a task later: a few presets and a date and time.
struct StartLaterSheet: View {
    @Binding var value: Date?
    @Environment(\.dismiss) private var dismiss
    @State private var at = Date().addingTimeInterval(3600)

    private func pick(_ date: Date?) {
        Haptics.select()
        value = date
        dismiss()
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    if value != nil { Button("Start right away instead", systemImage: "bolt") { pick(nil) }.foregroundStyle(SF.ink) }
                    ForEach(NewTaskModel.startPresets(now: Date()), id: \.label) { p in
                        Button { pick(p.at) } label: {
                            HStack {
                                Text(p.label).foregroundStyle(SF.ink)
                                Spacer()
                                Text(Format.startTime(p.at, now: Date())).monospacedDigit().foregroundStyle(SF.muted)
                            }
                            .contentShape(Rectangle())
                        }
                    }
                } footer: {
                    Text("No machine picks it up until then. You can start it early or cancel it from its page.")
                }
                Section {
                    DatePicker("At", selection: $at, in: Date()...Date().addingTimeInterval(Double(NewTaskModel.maxStartDays) * 86_400))
                    Button("Start \(Format.startTime(at, now: Date()))") { pick(at) }.fontWeight(.semibold).foregroundStyle(SF.ink)
                }
            }
            .ground()
            .navigationTitle("Start later")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .onAppear { if let value { at = value } }
    }
}

// MARK: Repos

/// Every repo on your machines: recent ones, then pinned ones, and a search for the rest.
struct RepoSheet: View {
    var value: String
    var repos: [String]
    var online: Set<String>
    var onPick: (String) -> Void
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""

    private var fleet: FleetStore { stores.fleet }
    private var pinned: Set<String> { fleet.added ?? [] }

    private var rows: [RepoSearch.Row] {
        var folders: [String: [String]] = [:]
        for w in fleet.mine { for r in w.capabilities.repos { folders[r.key, default: []].append(r.name) } }
        return RepoSearch.rows(repos: repos, pinned: pinned, recent: fleet.taskRepos, query: query, current: value, folders: folders)
    }

    var body: some View {
        let rows = rows
        NavigationStack {
            List {
                ForEach([RepoSearch.Section.recent, .pinned, .all, .other, .matches], id: \.self) { section in
                    let here = rows.filter { $0.section == section }
                    if !here.isEmpty {
                        Section(section.heading ?? "") { ForEach(here, id: \.repo) { row($0.repo) } }
                    }
                }
                let more = RepoSearch.hiddenCount(repos: repos, shown: rows, query: query)
                if more > 0 { Text("\(Format.plural(more, "more repo")) on your machines: search to find \(more == 1 ? "it" : "them").").font(.footnote).foregroundStyle(SF.muted).listRowBackground(Color.clear) }
                if rows.isEmpty {
                    if repos.isEmpty {
                        ContentUnavailableView("No repos yet", systemImage: "folder", description: Text("Clone a git repo on one of your machines, and it shows up here.")).listRowBackground(Color.clear)
                    } else {
                        ContentUnavailableView.search(text: query).listRowBackground(Color.clear)
                    }
                }
            }
            .ground()
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search \(Format.plural(repos.count, "repo"))")
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .navigationTitle("Repo")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }

    private func row(_ repo: String) -> some View {
        let isPinned = pinned.contains(repo)
        return ChoiceRow(ProjectIcon.name(repo), hint: owner(repo), selected: repo == value, disabledReason: online.contains(repo) ? nil : "Its machine is offline", action: {
            onPick(repo)
            dismiss()
        }) {
            ProjectIconView(repo: repo, icon: fleet.projects.icon(repo), size: 26, relativeTo: .body)
        }
        .swipeActions(edge: .trailing) {
            Button(isPinned ? "Unpin" : "Pin", systemImage: isPinned ? "pin.slash" : "pin") {
                Haptics.tap()
                Task { await fleet.togglePinned(repo) }
            }
            .tint(SF.run)
        }
        .contextMenu { Button(isPinned ? "Unpin" : "Pin to top", systemImage: isPinned ? "pin.slash" : "pin") { Task { await fleet.togglePinned(repo) } } }
    }

    /// `acme` for acme/storefront; nothing when the label is the name.
    private func owner(_ repo: String) -> String? {
        let label = Format.repoLabel(repo)
        return label == ProjectIcon.name(repo) ? nil : label
    }
}
