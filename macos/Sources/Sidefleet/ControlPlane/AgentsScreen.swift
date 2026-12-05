import SidefleetKit
import SwiftUI

/// Every agent in the org: who owns it, where it runs, what it's doing.
struct AgentsScreen: View {
    @Environment(Stores.self) private var stores
    @State private var query = ""
    @State private var filter = "all"
    @State private var registering = false

    private var control: ControlStore { stores.control }
    private var all: [ControlAgent] { control.agents ?? [] }
    private var rows: [ControlAgent] {
        all.filter { (filter == "all" || $0.status == filter || (filter == "unowned" && $0.owner == nil)) && $0.matches(query) }
    }

    var body: some View {
        CPPage(title: "Agents", detail: "Agents launched through Sidefleet register themselves. Others register with POST /v1/agents.") {
            Button {
                registering = true
            } label: {
                Label("Register agent", systemImage: "plus")
            }
            .buttonStyle(PrimaryButtonStyle())
        } content: {
            HStack(spacing: 10) {
                TextField("Filter by name, owner, team or ID", text: $query)
                    .textFieldStyle(.roundedBorder)
                    .frame(width: 300)
                CPPills(items: pills, selection: $filter)
                Spacer()
            }
            VStack(spacing: 0) {
                header
                ForEach(rows) { a in
                    Divider()
                    row(a)
                }
                if control.agents != nil && rows.isEmpty {
                    Divider()
                    Text(all.isEmpty ? "No agents yet. Connect a machine with Claude Code, Codex, opencode or Antigravity, or register one."
                                     : "No agents match that filter.")
                        .font(SF.font(13)).foregroundStyle(SF.muted).frame(maxWidth: .infinity).padding(32)
                }
                if control.agents == nil { ProgressView().frame(maxWidth: .infinity).padding(32) }
            }
            .card(cornerRadius: 12)
        }
        .task(id: stores.fleet.org?.id) { await control.loadAgents() }
        .onAppear {
            if !control.agentsFilter.isEmpty {
                filter = control.agentsFilter
                control.agentsFilter = ""
            }
        }
        .sheet(isPresented: $registering) { RegisterAgentSheet() }
    }

    private var pills: [CPPills.Item] {
        func n(_ s: String) -> Int { all.filter { $0.status == s }.count }
        return [CPPills.Item(id: "all", label: "All", count: all.count), CPPills.Item(id: "running", label: "Running", count: n("running")),
                CPPills.Item(id: "waiting", label: "Waiting", count: n("waiting")), CPPills.Item(id: "idle", label: "Idle", count: n("idle")),
                CPPills.Item(id: "suspended", label: "Suspended", count: n("suspended"))]
            + (all.contains { $0.owner == nil } || filter == "unowned" ? [CPPills.Item(id: "unowned", label: "No owner", count: all.filter { $0.owner == nil }.count)] : [])
    }

    private var header: some View {
        HStack(spacing: 14) {
            Text("Agent").frame(maxWidth: .infinity, alignment: .leading)
            Text("Owner").frame(width: 130, alignment: .leading)
            Text("Runtime · host").frame(width: 150, alignment: .leading)
            Text("Model").frame(width: 140, alignment: .leading)
            Text("Status").frame(width: 160, alignment: .leading)
            Text("Last activity").frame(width: 90, alignment: .leading)
            Text("Risk").frame(width: 80, alignment: .leading)
        }
        .font(SF.font(11.5, .medium))
        .foregroundStyle(SF.muted)
        .padding(.horizontal, 16)
        .padding(.vertical, 9)
    }

    private func row(_ a: ControlAgent) -> some View {
        Button {
            stores.route = .control(.agent(a.id))
        } label: {
            HStack(spacing: 14) {
                VStack(alignment: .leading, spacing: 1) {
                    Text(a.name).font(SF.font(13, .medium)).lineLimit(1)
                    Text(a.id).font(SF.mono(11)).foregroundStyle(SF.muted).lineLimit(1)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                VStack(alignment: .leading, spacing: 1) {
                    Text(a.ownerLabel).foregroundStyle(a.owner == nil ? SF.queueInk : SF.ink)
                    if !a.team.isEmpty { Text(a.team).font(SF.font(11.5)).foregroundStyle(SF.muted) }
                }
                .font(SF.font(13))
                .frame(width: 130, alignment: .leading)
                VStack(alignment: .leading, spacing: 1) {
                    Text(a.kindName).font(SF.font(13))
                    Text(a.host).font(SF.font(11.5)).foregroundStyle(SF.muted)
                }
                .frame(width: 150, alignment: .leading)
                Text(a.model).font(SF.mono(12)).lineLimit(1).frame(width: 140, alignment: .leading)
                CPChip(label: a.statusLabel).frame(width: 160, alignment: .leading)
                Text(a.lastActiveAt.map { Format.ago($0, now: stores.fleet.now) } ?? "never").font(SF.font(12.5)).foregroundStyle(SF.muted)
                    .frame(width: 90, alignment: .leading)
                CPChip(label: a.riskLabel, dot: false).frame(width: 80, alignment: .leading)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .contentShape(Rectangle())
            .hoverBackground(cornerRadius: 0)
        }
        .buttonStyle(.plain)
    }
}

/// Registering a custom agent: what it is, then its key, shown once.
struct RegisterAgentSheet: View {
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var form = NewAgent()
    @State private var busy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Register an agent").font(SF.font(15, .semibold))
            if let fresh = stores.control.freshKey {
                Text("\(fresh.agent) is registered. Give it this key for the gateway (Bearer sfk_…). It's shown once; only its digest is kept.")
                    .font(SF.font(13)).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true)
                CopyBlock(shown: fresh.key)
                HStack {
                    Spacer()
                    Button("Done") {
                        stores.control.freshKey = nil
                        dismiss()
                    }
                    .buttonStyle(PrimaryButtonStyle())
                    .keyboardShortcut(.defaultAction)
                }
            } else {
                Text("For an agent Sidefleet doesn't run: it reports what it does and asks the gateway before acting, with its own key.")
                    .font(SF.font(13)).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true)
                field("Name", "support-triage-bot", $form.name)
                field("Description", "What it does", $form.description)
                HStack(spacing: 10) {
                    field("Team", "Platform", $form.team)
                    field("Model", "claude-haiku-5-5", $form.model)
                }
                HStack(spacing: 10) {
                    field("Runtime", "Kubernetes", $form.runtime)
                    field("Host", "k8s-agents", $form.host)
                }
                Picker("Risk", selection: $form.risk) {
                    Text("Unknown").tag("unknown")
                    Text("Low").tag("low")
                    Text("Medium").tag("medium")
                    Text("High").tag("high")
                }
                .pickerStyle(.segmented)
                HStack {
                    Spacer()
                    Button("Cancel") { dismiss() }.buttonStyle(SecondaryButtonStyle()).keyboardShortcut(.cancelAction)
                    Button(busy ? "Registering…" : "Register") {
                        busy = true
                        Task {
                            _ = await stores.control.register(form)
                            busy = false
                        }
                    }
                    .buttonStyle(PrimaryButtonStyle())
                    .keyboardShortcut(.defaultAction)
                    .disabled(busy || form.name.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
        }
        .padding(22)
        .frame(width: 520)
    }

    private func field(_ label: String, _ placeholder: String, _ text: Binding<String>) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(SF.font(11.5)).foregroundStyle(SF.muted)
            TextField(placeholder, text: text).textFieldStyle(.roundedBorder)
        }
    }
}
