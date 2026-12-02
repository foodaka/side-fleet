import SidefleetKit
import SwiftUI

/// The org's policies: its safety level, each rule with its switch, an editor, and trying an action.
struct PoliciesScreen: View {
    @Environment(Stores.self) private var stores
    @State private var selected: String?
    /// Editing a new policy rather than one in the list.
    @State private var creating = false
    @State private var draft = PolicyDraft()
    @State private var saving = false

    private var control: ControlStore { stores.control }
    private var owner: Bool { control.isOwner }
    private var sorted: [ControlPolicy] { (control.policies ?? []).sorted { ($0.priority, $0.name) < ($1.priority, $1.name) } }
    private var current: ControlPolicy? { creating ? nil : sorted.first { $0.id == selected } ?? sorted.first }

    var body: some View {
        CPPage(title: "Policies",
               detail: "Checked at the tool-call boundary before anything runs. Lowest priority number wins. If evaluation is unavailable, protected actions are denied.") {
            let locked = !control.entitlements.customPolicies
            HStack(spacing: 8) {
                if locked { PlanChip() }
                Button {
                    creating = true
                    draft = PolicyDraft()
                } label: {
                    Label("New policy", systemImage: locked ? "lock" : "plus")
                }
                .buttonStyle(PrimaryButtonStyle())
                .disabled(!owner || locked)
                .help(locked ? Entitlements.customPoliciesLine : "")
            }
        } content: {
            ModeControl()
            if control.policies?.isEmpty == true && stores.fleet.enforcement == .off {
                CPEmpty(symbol: "checkmark.shield", title: "No policies yet",
                        detail: "Pick Watch only, Balanced or Strict above and Sidefleet adds its default policies, which you can then change.")
            } else {
                // Side by side when the window has room for both; else the editor under the list,
                // rather than cut off at the right.
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .top, spacing: 12) {
                        list.frame(minWidth: 520)
                        editor.frame(width: 360)
                    }
                    VStack(alignment: .leading, spacing: 12) {
                        list
                        editor.frame(maxWidth: .infinity)
                    }
                }
            }
            TryAction()
        }
        .task(id: stores.fleet.org?.id) { await control.loadPolicies() }
        .onChange(of: current?.id) { _, _ in if let p = current { draft = PolicyDraft(p) } }
        .onAppear { if let p = current { draft = PolicyDraft(p) } }
    }

    private var list: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Text("Policy").frame(maxWidth: .infinity, alignment: .leading)
                Text("Scope").frame(width: 110, alignment: .leading)
                Text("Decision").frame(width: 150, alignment: .leading)
                Text("Priority").frame(width: 52, alignment: .leading)
                Text("Active").frame(width: 44, alignment: .leading)
            }
            .font(SF.font(11.5, .medium))
            .foregroundStyle(SF.muted)
            .padding(.horizontal, 16)
            .padding(.vertical, 9)
            ForEach(sorted) { p in
                Divider()
                HStack(spacing: 12) {
                    Button {
                        creating = false
                        selected = p.id
                    } label: {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(p.name).font(SF.font(13, .medium)).foregroundStyle(SF.ink).lineLimit(1)
                            Text(p.description).font(SF.font(12)).foregroundStyle(SF.muted).lineLimit(2).multilineTextAlignment(.leading)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(p.scopeName).font(SF.font(12.5))
                        Text(p.appliesLabel).font(SF.font(11.5)).foregroundStyle(SF.muted).lineLimit(2)
                            .help(p.scope == "repo" ? p.appliesTo : "")
                    }
                    .frame(width: 110, alignment: .leading)
                    CPChip(label: p.decided).frame(width: 150, alignment: .leading)
                    Text("\(p.priority)").font(SF.mono(12)).frame(width: 52, alignment: .leading)
                    Toggle("", isOn: Binding(get: { p.active }, set: { on in Task { await control.setActive(p, on) } }))
                        .toggleStyle(.switch)
                        .controlSize(.small)
                        .labelsHidden()
                        .disabled(!owner)
                        .help("\(p.active ? "Turn off" : "Turn on") \(p.name)")
                        .frame(width: 44, alignment: .leading)
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 9)
                .background(current?.id == p.id && !creating ? SF.fill : .clear)
            }
        }
        .card(cornerRadius: 12)
    }

    private var editor: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(creating ? "New policy" : "Edit policy").font(SF.font(14, .semibold))
                Spacer()
                if let p = current {
                    CPChip(label: p.active ? Labelled("Active", .ok) : Labelled("Inactive", .off), dot: false)
                }
            }
            let examples = PolicyExamples(decision: draft.decision)
            field("Name") { TextField(examples.name, text: $draft.name).textFieldStyle(.roundedBorder) }
            field("Description") { TextField("What it's for", text: $draft.description, axis: .vertical).lineLimit(2...4).textFieldStyle(.roundedBorder) }
            HStack(spacing: 10) {
                field("Scope") {
                    Picker("Scope", selection: $draft.scope) {
                        Text("Organisation").tag("org")
                        Text("Team").tag("team")
                        Text("Agent").tag("agent")
                        Text("Repo").tag("repo")
                    }
                    .labelsHidden()
                }
                field("Priority") { TextField("50", value: $draft.priority, format: .number).textFieldStyle(.roundedBorder) }
            }
            if draft.scope != "org" {
                field(draft.scope == "team" ? "Team" : draft.scope == "repo" ? "Repo" : "Agent") {
                    if draft.scope == "agent" {
                        Picker("Agent", selection: $draft.appliesTo) {
                            Text("Pick an agent").tag("")
                            ForEach(control.agents ?? []) { a in Text(a.name).tag(a.id) }
                        }
                        .labelsHidden()
                        .task { if control.agents == nil { await control.loadAgents() } }
                    } else {
                        TextField(draft.scope == "team" ? examples.team : examples.repo, text: $draft.appliesTo).textFieldStyle(.roundedBorder)
                    }
                }
            }
            field("Tools and actions, one per line") {
                TextEditor(text: $draft.tools)
                    .font(SF.mono(12))
                    .frame(height: 64)
                    .padding(4)
                    .overlay(alignment: .topLeading) {
                        // A text editor has no placeholder of its own.
                        if draft.tools.isEmpty {
                            Text(examples.tools).font(SF.mono(12)).foregroundStyle(SF.faint).padding(.horizontal, 9).padding(.vertical, 4).allowsHitTesting(false)
                        }
                    }
                    .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(SF.input))
            }
            field("Action category") { TextField(examples.category, text: $draft.category).textFieldStyle(.roundedBorder) }
            field("What the agent is told") {
                TextField(examples.guidance, text: $draft.guidance, axis: .vertical)
                    .lineLimit(1...3)
                    .textFieldStyle(.roundedBorder)
            }
            field("Decision") {
                Picker("Decision", selection: $draft.decision) {
                    Text("Allow").tag("allow")
                    Text("Require approval").tag("require_approval")
                    Text("Deny").tag("deny")
                }
                .pickerStyle(.segmented)
                .labelsHidden()
            }
            if let p = current, p.edited {
                Text("Edited by hand, so changing the safety level leaves it as it is.").font(SF.font(11.5)).foregroundStyle(SF.muted)
            }
            Divider()
            HStack(spacing: 8) {
                Text("Saving writes a policy.updated record to the audit log.").font(SF.font(11.5)).foregroundStyle(SF.muted)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer()
                if let p = current, !p.builtin {
                    Button {
                        Task { await control.delete(p) }
                    } label: {
                        Image(systemName: "trash")
                    }
                    .buttonStyle(SecondaryButtonStyle(tint: SF.errInk))
                    .help("Delete \(p.name)")
                }
                Button(saving ? "Saving…" : creating ? "Create" : "Save changes") {
                    saving = true
                    Task {
                        if let saved = await control.save(creating ? nil : current?.id, draft) {
                            creating = false
                            selected = saved.id
                        }
                        saving = false
                    }
                }
                .buttonStyle(PrimaryButtonStyle())
                .disabled(saving || draft.name.trimmingCharacters(in: .whitespaces).isEmpty || draft.toolList.isEmpty)
            }
        }
        .disabled(!owner)
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .card(cornerRadius: 12)
    }

    private func field<V: View>(_ label: String, @ViewBuilder _ content: () -> V) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(SF.font(11.5)).foregroundStyle(SF.muted)
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// The org's safety level, as the safety step offers it, plus Off. Balanced and Strict are locked
/// when the org's plan doesn't include them, except the one it's already in.
private struct ModeControl: View {
    @Environment(Stores.self) private var stores
    @State private var busy = false
    /// Leaving Balanced or Strict for a level it can't come back from: asked first.
    @State private var confirming: EnforcementMode?

    var body: some View {
        let mode = stores.fleet.enforcement
        let locked = stores.control.lockedModes
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .center, spacing: 14) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Safety level").font(SF.font(13.5, .semibold))
                    Text(mode == .off ? "Off: nothing is checked." : mode.detail).font(SF.font(12)).foregroundStyle(SF.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer()
                Picker("Safety level", selection: Binding(get: { mode }, set: { next in
                    guard next != mode, !locked.contains(next) else { return }
                    if stores.control.entitlements.leavingForGood(from: mode, to: next) {
                        confirming = next
                    } else {
                        change(to: next)
                    }
                })) {
                    Text("Off").tag(EnforcementMode.off)
                    ForEach(EnforcementMode.choices) { m in Text(m.title).tag(m).selectionDisabled(locked.contains(m)) }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .frame(width: 360)
                .disabled(busy || !stores.control.isOwner)
                .help(stores.control.isOwner ? (locked.isEmpty ? "Changing it rewrites the default policies; ones edited by hand stay" : Entitlements.enforcementLine) : "Only org owners change the safety level")
            }
            if !locked.isEmpty { PlanLine(text: Entitlements.enforcementLine) }
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 14)
        .card(cornerRadius: 12)
        .alert(Entitlements.leaveQuestion(to: confirming ?? .watch).title, isPresented: Binding(get: { confirming != nil }, set: { if !$0 { confirming = nil } })) {
            Button("Switch", role: .destructive) {
                if let next = confirming { change(to: next) }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(Entitlements.leaveQuestion(to: confirming ?? .watch).message)
        }
    }

    private func change(to next: EnforcementMode) {
        busy = true
        Task {
            await stores.control.setMode(next)
            busy = false
        }
    }
}

/// "Team plan", on something the org's plan doesn't include.
struct PlanChip: View {
    var body: some View {
        CPChip(label: Labelled("Team plan", .off), dot: false)
    }
}

/// One line under something the org's plan doesn't include: what it's part of, and a link to the plans.
struct PlanLine: View {
    var text: String

    var body: some View {
        HStack(spacing: 6) {
            Text(text).foregroundStyle(SF.muted)
            Link("See plans", destination: Entitlements.plansURL).foregroundStyle(SF.ink)
        }
        .font(SF.font(12.5))
    }
}

/// "Try an action against these policies": the gateway's own check, as a task of this agent in
/// this repo would get it, without acting on it.
private struct TryAction: View {
    @Environment(Stores.self) private var stores
    @State private var agent = ""
    @State private var repo = ""
    @State private var tool = "shell.exec"
    @State private var action = "psql \"$PROD_DB\" -c \"SELECT count(*) FROM invoices\""
    @State private var busy = false

    var body: some View {
        let control = stores.control
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Try an action against these policies").font(SF.font(14, .semibold))
                Spacer()
                Text("The gateway's own check, as a task of this agent in this repo would get it").font(SF.font(12)).foregroundStyle(SF.muted)
            }
            HStack(alignment: .bottom, spacing: 10) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Agent").font(SF.font(11.5)).foregroundStyle(SF.muted)
                    Picker("Agent", selection: $agent) {
                        Text("Any agent").tag("")
                        ForEach(control.agents ?? []) { a in Text(a.name).tag(a.id) }
                    }
                    .labelsHidden()
                }
                .frame(width: 200)
                VStack(alignment: .leading, spacing: 4) {
                    Text("Repository").font(SF.font(11.5)).foregroundStyle(SF.muted)
                    Picker("Repository", selection: $repo) {
                        Text("No repository (skips repo rules)").tag("")
                        ForEach(control.evaluationRepos, id: \.self) { r in Text(Format.repoLabel(r)).tag(r) }
                    }
                    .labelsHidden()
                    .help(repo.isEmpty ? "Repo rules only apply to a task in that repo" : repo)
                }
                .frame(width: 200)
                VStack(alignment: .leading, spacing: 4) {
                    Text("Tool").font(SF.font(11.5)).foregroundStyle(SF.muted)
                    TextField("shell.exec", text: $tool).font(SF.mono(12)).textFieldStyle(.roundedBorder)
                }
                .frame(width: 160)
                VStack(alignment: .leading, spacing: 4) {
                    Text("Action").font(SF.font(11.5)).foregroundStyle(SF.muted)
                    TextField("git push origin main", text: $action).font(SF.mono(12)).textFieldStyle(.roundedBorder)
                }
                Button(busy ? "Checking…" : "Check") {
                    busy = true
                    Task {
                        await control.evaluate(agent: agent.isEmpty ? nil : agent, repo: repo.isEmpty ? nil : repo, tool: tool, action: action)
                        busy = false
                    }
                }
                .buttonStyle(SecondaryButtonStyle())
                .disabled(busy || tool.trimmingCharacters(in: .whitespaces).isEmpty)
            }
            if let e = control.evaluation {
                HStack(alignment: .top, spacing: 12) {
                    CPChip(label: e.decided)
                    VStack(alignment: .leading, spacing: 2) {
                        if let p = e.policy {
                            Text("Matched \(p.name) (priority \(p.priority ?? 0))").font(SF.font(13, .medium))
                        } else {
                            Text("No policy matched: the built-in default deny").font(SF.font(13, .medium))
                        }
                        if !e.overridden.isEmpty {
                            Text("Also matched " + e.overridden.map { "\($0.name) (priority \($0.priority), \(ControlLabels.decision($0.decision).label.lowercased()))" }.joined(separator: ", ")
                                 + ". The lower number wins.")
                                .font(SF.font(12)).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true)
                        }
                        if !e.reason.isEmpty { Text(e.reason).font(SF.font(12)).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true) }
                        if let note = e.uncheckedNote {
                            Text(note).font(SF.font(12)).foregroundStyle(SF.queueInk).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    Spacer()
                    Text(String(format: "%.1f ms", e.elapsedMs)).font(SF.mono(11.5)).foregroundStyle(SF.muted)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 12)
                .background(SF.fill, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 18)
        .card(cornerRadius: 12)
        .task(id: stores.fleet.org?.id) { if control.agents == nil { await control.loadAgents() } }
    }
}
