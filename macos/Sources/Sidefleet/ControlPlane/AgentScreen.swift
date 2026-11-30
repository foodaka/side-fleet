import SidefleetKit
import SwiftUI

/// One agent: who owns it, what it can do, what it did, and suspending or reactivating it.
struct AgentScreen: View {
    var agentID: String
    @Environment(Stores.self) private var stores
    @State private var tab = "overview"
    @State private var owning: OwnerSheet.Mode?
    @State private var editing = false

    private var control: ControlStore { stores.control }
    private var detail: AgentDetail? { control.detail?.agent.id == agentID ? control.detail : nil }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                Button {
                    stores.route = .control(.agents)
                } label: {
                    Label("All agents", systemImage: "chevron.left").font(SF.font(13))
                }
                .buttonStyle(LinkButtonStyle())
                if let d = detail {
                    header(d.agent)
                    banners(d.agent)
                    CPTabs(tabs: [("overview", "Overview"), ("perms", "Permissions & policies"), ("activity", "Activity"), ("audit", "Audit history")],
                           selection: $tab)
                    switch tab {
                    case "perms": permissions(d)
                    case "activity": activity
                    case "audit": audit
                    default: overview(d)
                    }
                } else {
                    ProgressView().frame(maxWidth: .infinity).padding(40)
                }
            }
            .column(SF.wideColumn)
            .padding(.horizontal, 28)
            .padding(.top, 20)
            .padding(.bottom, 40)
        }
        .background(SF.background)
        .task(id: agentID) {
            while !Task.isCancelled {
                await control.loadAgent(agentID)
                try? await Task.sleep(for: .seconds(15))
            }
        }
        .sheet(isPresented: Binding(get: { stores.suspendAgent == agentID }, set: { if !$0 { stores.suspendAgent = nil } })) {
            if let a = detail?.agent { SuspendSheet(agent: a, pending: a.pendingApprovals) }
        }
        .sheet(isPresented: Binding(get: { owning != nil }, set: { if !$0 { owning = nil } })) {
            if let a = detail?.agent, let owning { OwnerSheet(agent: a, mode: owning) }
        }
        .sheet(isPresented: $editing) {
            if let a = detail?.agent { EditAgentSheet(agent: a) }
        }
        .sheet(isPresented: Binding(get: { control.freshKey != nil }, set: { if !$0 { control.freshKey = nil } })) {
            if let fresh = control.freshKey {
                VStack(alignment: .leading, spacing: 12) {
                    Text("A new key for \(fresh.agent)").font(SF.font(15, .semibold))
                    Text("Shown once; the old key stops working. Give it to the agent for the gateway.").font(SF.font(13)).foregroundStyle(SF.muted)
                    CopyBlock(shown: fresh.key)
                    HStack {
                        Spacer()
                        Button("Done") { control.freshKey = nil }.buttonStyle(PrimaryButtonStyle()).keyboardShortcut(.defaultAction)
                    }
                }
                .padding(22)
                .frame(width: 480)
            }
        }
    }

    private func header(_ a: ControlAgent) -> some View {
        HStack(alignment: .top, spacing: 16) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 10) {
                    Text(a.name).font(SF.font(22, .semibold)).tracking(-0.3)
                    CPChip(label: a.statusLabel)
                    CPChip(label: Labelled("\(a.riskLabel.label) risk", a.riskLabel.tone), dot: false)
                }
                if !a.description.isEmpty { Text(a.description).font(SF.font(13)).foregroundStyle(SF.muted) }
                Text("\(a.id) · registered \(a.createdAt.map { Format.shortDate($0) } ?? "")").font(SF.mono(11.5)).foregroundStyle(SF.muted)
            }
            Spacer()
            HStack(spacing: 8) {
                Button("Edit permissions") { tab = "perms" }.buttonStyle(SecondaryButtonStyle())
                if a.isSuspended {
                    Button {
                        Task { await control.reactivate(a.id) }
                    } label: {
                        Label("Reactivate", systemImage: "power")
                    }
                    .buttonStyle(PrimaryButtonStyle())
                    .disabled(!control.isOwner)
                    .help(control.isOwner ? "Let it take tasks and make calls again" : "Only org owners reactivate agents")
                } else {
                    Button {
                        stores.suspendAgent = a.id
                    } label: {
                        Label("Suspend agent", systemImage: "nosign")
                    }
                    .buttonStyle(SecondaryButtonStyle(tint: SF.errInk))
                    .disabled(!control.isOwner)
                    .help(control.isOwner ? "Block its new tasks and tool calls" : "Only org owners suspend agents")
                }
            }
        }
    }

    @ViewBuilder private func banners(_ a: ControlAgent) -> some View {
        if a.isSuspended, let s = a.suspension {
            CPBanner(tone: .err, symbol: "exclamationmark.octagon",
                     title: "Suspended \(s.at.map { Format.ago($0, now: stores.fleet.now) } ?? "") by \(s.by). \(s.reason)",
                     detail: "New tasks and tool calls are refused at the execution gateway and Sidefleet-managed credentials are revoked. Processes started outside Sidefleet are not stopped by a suspension.")
        }
        if a.owner == nil {
            CPBanner(tone: .warn, symbol: "person.crop.circle.badge.questionmark", title: "No one owns this agent.",
                     detail: "\(a.source == "discovered" ? "It was discovered from a machine of this org." : "It was registered without an owner.") Its actions count as unattributed until someone takes responsibility for it.") {
                HStack(spacing: 8) {
                    Button("Claim") {
                        if control.claimNeedsName { owning = .claim } else { Task { await control.claim(a.id) } }
                    }
                    .buttonStyle(SecondaryButtonStyle(height: 26))
                    .help("Assign it to you")
                    if control.isOwner {
                        Button("Assign owner") { owning = .assign }
                            .buttonStyle(SecondaryButtonStyle(height: 26))
                            .help("Give it to someone")
                    }
                }
            }
        }
    }

    private func overview(_ d: AgentDetail) -> some View {
        let a = d.agent
        return VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top, spacing: 12) {
                CPSection(title: "Identity & configuration") {
                    if control.canEdit(a) {
                        Button("Edit") { editing = true }.buttonStyle(LinkButtonStyle()).font(SF.font(12))
                    }
                } content: {
                    VStack(spacing: 0) {
                        KVRow(label: "Owner", value: a.ownerLabel, warn: a.owner == nil)
                        KVRow(label: "Team", value: a.team)
                        KVRow(label: "Agent type", value: a.kindName)
                        KVRow(label: "Model", value: a.provider.isEmpty ? a.model : "\(a.model) · \(a.provider)", mono: true)
                        KVRow(label: "Runtime", value: a.runtime)
                        KVRow(label: "Host machine", value: a.host, mono: true)
                        KVRow(label: "Environment", value: a.environment)
                        KVRow(label: "Last active", value: a.lastActiveAt.map { Format.ago($0, now: stores.fleet.now) } ?? "Never")
                        KVRow(label: "Credentials", value: a.credentials.isEmpty ? "None held for this agent" : a.credentials.joined(separator: ", "))
                        if a.source == "registered" {
                            HStack {
                                Text("Agent key for the gateway").font(SF.font(12.5)).foregroundStyle(SF.muted)
                                Spacer()
                                Button("Issue a new key") { Task { await control.reissueKey(a.id) } }
                                    .buttonStyle(LinkButtonStyle())
                                    .font(SF.font(12.5))
                                    .disabled(a.isSuspended)
                            }
                            .padding(.vertical, 8)
                        }
                    }
                    .padding(.horizontal, 20)
                    .padding(.bottom, 8)
                }
                CPSection(title: "What it can do") {
                    Button("Details") { tab = "perms" }.buttonStyle(LinkButtonStyle()).font(SF.font(12))
                } content: {
                    VStack(spacing: 0) {
                        ForEach(d.permissions) { p in
                            Divider()
                            HStack {
                                Text(p.action).font(SF.font(13))
                                Spacer()
                                CPChip(label: p.decided)
                            }
                            .padding(.vertical, 7)
                        }
                    }
                    .padding(.horizontal, 20)
                    .padding(.bottom, 8)
                }
            }
            CPSection(title: "Recent activity") {
                if control.agentActivity.isEmpty {
                    Divider()
                    Text("No instrumented activity yet.").font(SF.font(13)).foregroundStyle(SF.muted).padding(20)
                } else {
                    ActivityRows(events: Array(control.agentActivity.prefix(5)), showOwner: false)
                }
            }
            if !d.incidents.isEmpty {
                CPSection(title: "Incident history") {
                    ForEach(d.incidents) { i in
                        Divider()
                        VStack(alignment: .leading, spacing: 4) {
                            HStack(spacing: 8) {
                                CPChip(label: i.isOpen ? Labelled("Open", .err) : Labelled("Reactivated", .ok))
                                Text("Suspended \(i.suspendedAt.map { Format.ago($0, now: stores.fleet.now) } ?? "") by \(i.suspendedBy)").font(SF.font(13, .medium))
                            }
                            Text(i.reason).font(SF.font(13))
                            Text(incidentLine(i)).font(SF.font(12)).foregroundStyle(SF.muted)
                            if let note = i.notStopped { Text(note).font(SF.font(12)).foregroundStyle(SF.queueInk).fixedSize(horizontal: false, vertical: true) }
                            if let by = i.reactivatedBy { Text("Reactivated by \(by)").font(SF.font(12)).foregroundStyle(SF.muted) }
                        }
                        .padding(.horizontal, 20)
                        .padding(.vertical, 12)
                    }
                }
            }
        }
    }

    private func incidentLine(_ i: Incident) -> String {
        var parts: [String] = []
        parts.append(i.revoked.isEmpty ? "No credentials revoked" : "Revoked \(i.revoked.joined(separator: ", "))")
        parts.append("\(i.cancelledApprovals) approval\(i.cancelledApprovals == 1 ? "" : "s") cancelled")
        parts.append("\(i.cancelledRuns) task\(i.cancelledRuns == 1 ? "" : "s") stopped")
        return parts.joined(separator: " · ")
    }

    private func permissions(_ d: AgentDetail) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            CPSection(title: "Effective permissions") {
                Text("Resolved from the policies below at every tool call. The lowest priority number that matches wins; nothing matched means denied.")
                    .font(SF.font(12.5)).foregroundStyle(SF.muted).padding(.horizontal, 20).padding(.bottom, 8)
                HStack(spacing: 14) {
                    Text("Action").frame(maxWidth: .infinity, alignment: .leading)
                    Text("Tool").frame(width: 150, alignment: .leading)
                    Text("Decision").frame(width: 160, alignment: .leading)
                    Text("Decided by").frame(width: 200, alignment: .leading)
                }
                .font(SF.font(11.5, .medium))
                .foregroundStyle(SF.muted)
                .padding(.horizontal, 20)
                .padding(.vertical, 6)
                ForEach(d.permissions) { p in
                    Divider()
                    HStack(spacing: 14) {
                        Text(p.action).font(SF.font(13, .medium)).frame(maxWidth: .infinity, alignment: .leading)
                        Text(p.tool).font(SF.mono(12)).foregroundStyle(SF.muted).frame(width: 150, alignment: .leading)
                        CPChip(label: p.decided).frame(width: 160, alignment: .leading)
                        Text(p.source).font(SF.font(12.5)).foregroundStyle(SF.muted).frame(width: 200, alignment: .leading)
                    }
                    .padding(.horizontal, 20)
                    .padding(.vertical, 9)
                }
            }
            CPSection(title: "Assigned policies") {
                Button("Manage policies") { stores.route = .control(.policies) }.buttonStyle(SecondaryButtonStyle(height: 26))
            } content: {
                FlowChips(items: d.policies.map { "P\($0.priority ?? 0) \($0.name) · \($0.scope)" })
                    .padding(.horizontal, 20)
                    .padding(.bottom, 16)
            }
        }
    }

    private var activity: some View {
        VStack(spacing: 0) {
            if control.agentActivity.isEmpty {
                CPEmpty(symbol: "waveform.path.ecg", title: "No activity yet", detail: "Its tasks and tool calls show up here with what the policies decided.")
            } else {
                ActivityRows(events: control.agentActivity, showOwner: false).card(cornerRadius: 12)
            }
        }
    }

    private var audit: some View {
        VStack(spacing: 0) {
            if control.agentAudit.isEmpty {
                CPEmpty(symbol: "list.bullet.rectangle", title: "No governance records yet", detail: "Registration, suspensions, approvals and denied calls for this agent are recorded here.")
            } else {
                VStack(spacing: 0) {
                    ForEach(control.agentAudit) { r in
                        if r.id != control.agentAudit.first?.id { Divider() }
                        HStack(spacing: 14) {
                            Text(CPTime.clock(r.at)).font(SF.mono(11.5)).foregroundStyle(SF.muted).frame(width: 90, alignment: .leading)
                            Text(r.actor).font(SF.font(13)).lineLimit(1).frame(width: 150, alignment: .leading)
                            Text(r.event).font(SF.mono(12)).frame(width: 170, alignment: .leading)
                            Text(r.detail).font(SF.font(12.5)).foregroundStyle(SF.muted).lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
                            Text(r.shortHash).font(SF.mono(11.5)).foregroundStyle(SF.muted)
                        }
                        .padding(.horizontal, 16)
                        .padding(.vertical, 9)
                    }
                }
                .card(cornerRadius: 12)
            }
        }
    }
}

/// Chips that wrap onto more lines when there are many.
struct FlowChips: View {
    var items: [String]

    var body: some View {
        FlowLayout(spacing: 6) {
            ForEach(items, id: \.self) { item in
                Text(item)
                    .font(SF.font(12))
                    .foregroundStyle(SF.ink)
                    .padding(.horizontal, 9)
                    .frame(height: 24)
                    .background(SF.fill, in: Capsule())
            }
        }
    }
}

/// Lays children out left to right, wrapping when a row is full.
struct FlowLayout: Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? 600
        var x: CGFloat = 0, y: CGFloat = 0, row: CGFloat = 0
        for s in subviews {
            let size = s.sizeThatFits(.unspecified)
            if x > 0 && x + size.width > width {
                x = 0
                y += row + spacing
                row = 0
            }
            x += size.width + spacing
            row = max(row, size.height)
        }
        return CGSize(width: width, height: y + row)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX, y = bounds.minY, row: CGFloat = 0
        for s in subviews {
            let size = s.sizeThatFits(.unspecified)
            if x > bounds.minX && x + size.width > bounds.maxX {
                x = bounds.minX
                y += row + spacing
                row = 0
            }
            s.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(size))
            x += size.width + spacing
            row = max(row, size.height)
        }
    }
}

/// "Suspend <agent>?": what stops, what can't, and why.
struct SuspendSheet: View {
    var agent: ControlAgent
    var pending: Int
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var reason = ""
    @State private var revoke = true
    @State private var cancelRunning = true
    @State private var busy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Suspend \(agent.name)?").font(SF.font(17, .semibold))
                Text("Takes effect at the execution gateway straight away. You can reactivate it later; the suspension is kept in its incident history.")
                    .font(SF.font(13)).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true)
            }
            VStack(alignment: .leading, spacing: 4) {
                Text("Reason (goes in the audit log)").font(SF.font(11.5)).foregroundStyle(SF.muted)
                TextEditor(text: $reason)
                    .font(SF.font(13))
                    .frame(height: 64)
                    .padding(4)
                    .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(SF.input))
                    .accessibilityLabel("Reason")
            }
            Text("Stops new work").font(SF.font(12.5, .semibold))
            option(true, disabled: true, "Block new tasks and tool calls", "Always applies. Every call from this agent is denied with reason \"agent suspended\".")
            Toggle(isOn: $revoke) {
                optionText("Revoke Sidefleet-managed credentials",
                           (agent.credentials.isEmpty ? "None held for this agent" : agent.credentials.joined(separator: ", ")) + ". Credentials Sidefleet doesn't manage need rotating where they live.")
            }
            .toggleStyle(.checkbox)
            option(true, disabled: true, "Cancel pending approvals (\(pending))", "Requests waiting for a decision are marked cancelled.")
            Text("Stops work already running").font(SF.font(12.5, .semibold)).padding(.top, 4)
            Toggle(isOn: Binding(get: { agent.canCancel && cancelRunning }, set: { cancelRunning = $0 })) {
                optionText("Cancel the running task", agent.cancelNote)
            }
            .toggleStyle(.checkbox)
            .disabled(!agent.canCancel)
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.buttonStyle(SecondaryButtonStyle()).keyboardShortcut(.cancelAction)
                Button(busy ? "Suspending…" : "Suspend agent") {
                    busy = true
                    Task {
                        _ = await stores.control.suspend(agent.id, reason: reason, revokeCredentials: revoke, cancelRunning: cancelRunning)
                        busy = false
                        dismiss()
                    }
                }
                .buttonStyle(DangerButtonStyle())
                .disabled(busy)
            }
        }
        .padding(24)
        .frame(width: 540)
    }

    private func option(_ on: Bool, disabled: Bool, _ title: String, _ detail: String) -> some View {
        Toggle(isOn: .constant(on)) { optionText(title, detail) }
            .toggleStyle(.checkbox)
            .disabled(disabled)
    }

    private func optionText(_ title: String, _ detail: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(SF.font(13, .medium)).foregroundStyle(SF.ink)
            Text(detail).font(SF.font(12)).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// Red, for actions that stop things.
struct DangerButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(SF.font(13, .medium))
            .foregroundStyle(.white)
            .padding(.horizontal, 14)
            .frame(height: 32)
            .background(Color(red: 0.77, green: 0.17, blue: 0.17), in: Capsule())
            .opacity(configuration.isPressed ? 0.8 : 1)
    }
}
