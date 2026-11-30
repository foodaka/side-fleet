import SidefleetKit
import SwiftUI

/// The control plane's dashboard: agents, approvals, what the policies decided and what needs you.
struct ControlDashboardScreen: View {
    @Environment(Stores.self) private var stores

    private var control: ControlStore { stores.control }
    private var fleet: FleetStore { stores.fleet }

    var body: some View {
        CPPage(title: "Dashboard", detail: "Every agent in \(fleet.org?.name ?? "this org"): who owns it, what it is doing, and what it is allowed to do.") {
            if let s = control.summary {
                stats(s)
                HStack(alignment: .top, spacing: 12) {
                    governed(s)
                    decisions(s)
                }
            } else {
                ProgressView().frame(maxWidth: .infinity).padding(40)
            }
            attention
            recent
        }
        .task(id: fleet.org?.id) {
            while !Task.isCancelled {
                await control.loadDashboard()
                try? await Task.sleep(for: .seconds(15))
            }
        }
    }

    private func stats(_ s: ControlSummary) -> some View {
        HStack(spacing: 12) {
            stat("Registered agents", s.agentsTotal) {
                HStack(spacing: 4) {
                    Text("\(s.teams) team\(s.teams == 1 ? "" : "s")")
                    if s.unowned > 0 {
                        Text("·")
                        // Leads to the one agent, or the list showing only those.
                        Button("\(s.unowned) without an owner") {
                            let unowned = (control.agents ?? []).filter { $0.owner == nil }
                            if unowned.count == 1 {
                                stores.route = .control(.agent(unowned[0].id))
                            } else {
                                control.agentsFilter = "unowned"
                                stores.route = .control(.agents)
                            }
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(SF.queueInk)
                    }
                }
            }
            stat("Active now", s.running + s.waiting) { Text("\(s.running) running · \(s.waiting) waiting on approval") }
            stat("Suspended", s.suspended) { Text("New tasks and tool calls blocked") }
            VStack(alignment: .leading, spacing: 4) {
                Text("Pending approvals").font(SF.font(12)).foregroundStyle(SF.muted)
                HStack {
                    Text("\(s.pendingApprovals)").font(SF.font(28, .semibold)).monospacedDigit()
                    Spacer()
                    Button("Review") { stores.route = .control(.approvals) }.buttonStyle(SecondaryButtonStyle(height: 26))
                }
                Text(s.soonestExpiry.map { "Soonest expires \(Format.until($0, now: fleet.now))" } ?? "Nothing waiting")
                    .font(SF.font(12)).foregroundStyle(SF.muted)
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .card(cornerRadius: 12)
        }
    }

    private func stat<Note: View>(_ title: String, _ value: Int, @ViewBuilder note: () -> Note) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(SF.font(12)).foregroundStyle(SF.muted)
            Text("\(value)").font(SF.font(28, .semibold)).monospacedDigit()
            note().font(SF.font(12)).foregroundStyle(SF.muted).lineLimit(2)
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(cornerRadius: 12)
    }

    private func governed(_ s: ControlSummary) -> some View {
        let total = max(s.governedTotal, 1)
        func share(_ n: Int) -> Int { Int((Double(n) / Double(total) * 100).rounded()) }
        return VStack(alignment: .leading, spacing: 14) {
            Text("Governed activity").font(SF.font(14, .semibold))
            if s.governedTotal == 0 {
                Text("Nothing checked yet. Once agents run tasks, this shows how many of their actions were visible, owned and checked against a policy.")
                    .font(SF.font(13)).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true)
            } else {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Text("\(s.governedPercent)%").font(SF.font(40, .semibold)).monospacedDigit()
                    Text("of agent actions in the last 7 days were visible, attributed to an owner, and checked against a policy.")
                        .font(SF.font(13)).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true)
                }
                GeometryReader { g in
                    HStack(spacing: 2) {
                        Rectangle().fill(SF.ink).frame(width: g.size.width * Double(s.governed) / Double(total))
                        Rectangle().fill(SF.queue).frame(width: g.size.width * Double(s.noPolicy) / Double(total))
                        Rectangle().fill(SF.err)
                    }
                }
                .frame(height: 10)
                .clipShape(Capsule())
                VStack(spacing: 6) {
                    legend(SF.ink, "Governed", "\(Format.plural(s.governed, "action")) · \(share(s.governed))%")
                    legend(SF.queue, "Observed, no matching policy", "\(s.noPolicy.formatted()) · \(share(s.noPolicy))%")
                    legend(SF.err, "Unattributed (agent has no owner)", "\(s.unattributed.formatted()) · \(share(s.unattributed))%")
                }
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .card(cornerRadius: 12)
    }

    private func legend(_ color: Color, _ label: String, _ value: String) -> some View {
        HStack {
            RoundedRectangle(cornerRadius: 2).fill(color).frame(width: 9, height: 9)
            Text(label).font(SF.font(12.5))
            Spacer()
            Text(value).font(SF.font(12.5)).foregroundStyle(SF.muted).monospacedDigit()
        }
    }

    private func decisions(_ s: ControlSummary) -> some View {
        let peak = max(s.hours.map(\.total).max() ?? 1, 1)
        return VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("Policy decisions, last 24 hours").font(SF.font(14, .semibold))
                Spacer()
                Text("\(s.decisionsTotal.formatted()) evaluated").font(SF.font(12)).foregroundStyle(SF.muted).monospacedDigit()
            }
            HStack(spacing: 16) {
                legendDot(SF.off, "Allowed \(s.allowed.formatted())")
                legendDot(SF.queue, "Approval required \(s.approval)")
                legendDot(SF.err, "Denied \(s.denied)")
            }
            HStack(alignment: .bottom, spacing: 3) {
                ForEach(Array(s.hours.enumerated()), id: \.offset) { _, h in
                    VStack(spacing: 1) {
                        Spacer(minLength: 0)
                        if h.denied > 0 { RoundedRectangle(cornerRadius: 2).fill(SF.err).frame(height: bar(h.denied, peak)) }
                        if h.approval > 0 { RoundedRectangle(cornerRadius: 2).fill(SF.queue).frame(height: bar(h.approval, peak)) }
                        RoundedRectangle(cornerRadius: 2).fill(SF.off).frame(height: bar(h.allowed, peak))
                    }
                    .frame(maxWidth: .infinity)
                    .help("\(h.hour.map { Format.clock($0) } ?? "") · \(h.allowed) allowed, \(h.approval) approval, \(h.denied) denied")
                }
            }
            .frame(height: 136)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Hourly policy decisions over the last 24 hours")
            HStack {
                ForEach(Array(stride(from: 0, to: s.hours.count, by: 6)), id: \.self) { i in
                    Text(s.hours[i].hour.map { Format.clock($0) } ?? "")
                    Spacer()
                }
                Text("Now")
            }
            .font(SF.font(11.5))
            .foregroundStyle(SF.muted)
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .card(cornerRadius: 12)
    }

    private func bar(_ n: Int, _ peak: Int) -> CGFloat { max(2, CGFloat(n) / CGFloat(peak) * 120) }

    private func legendDot(_ color: Color, _ text: String) -> some View {
        HStack(spacing: 6) {
            RoundedRectangle(cornerRadius: 2).fill(color).frame(width: 9, height: 9)
            Text(text).font(SF.font(12)).foregroundStyle(SF.muted).monospacedDigit()
        }
    }

    private struct Attention: Identifiable {
        var id: String
        var tone: ControlTone
        var kind: String
        var title: String
        var meta: String
        var button: String
        var go: Route
    }

    private var attentionItems: [Attention] {
        var out: [Attention] = []
        for a in control.pending?.approvals ?? [] {
            let lowered: String = a.title.prefix(1).lowercased() + String(a.title.dropFirst())
            let what: String = a.title.isEmpty ? "use \(a.toolName)" : lowered
            out.append(Attention(id: "ap-\(a.id)", tone: .warn, kind: "Approval", title: "\(a.agent?.name ?? "An agent") is waiting: \(what)",
                                 meta: "Owner \(a.owner ?? "Unassigned") · expires \(Format.until(a.expiresAt, now: fleet.now))",
                                 button: "Review", go: .control(.approvals)))
        }
        for a in control.agents ?? [] where a.owner == nil {
            out.append(Attention(id: "own-\(a.id)", tone: .run, kind: "No owner", title: "An agent on \(a.host.isEmpty ? "a machine" : a.host) has no owner",
                                 meta: "\(a.kindName) · \(Format.ago(a.lastActiveAt ?? a.createdAt, now: fleet.now)) · its actions are unattributed",
                                 button: "Assign owner", go: .control(.agent(a.id))))
        }
        for a in control.agents ?? [] where a.isSuspended {
            out.append(Attention(id: "sus-\(a.id)", tone: .err, kind: "Suspended", title: "\(a.name) is suspended",
                                 meta: "By \(a.suspension?.by ?? "an owner"): \(a.suspension?.reason ?? "")", button: "Open incident", go: .control(.agent(a.id))))
        }
        return out
    }

    @ViewBuilder private var attention: some View {
        let items = attentionItems
        CPSection(title: "Needs attention") {
            Text("\(items.count) item\(items.count == 1 ? "" : "s")").font(SF.font(12)).foregroundStyle(SF.muted)
        } content: {
            if items.isEmpty {
                Divider()
                Text("Nothing needs you right now.").font(SF.font(13)).foregroundStyle(SF.muted).padding(20)
            }
            ForEach(items) { t in
                Divider()
                HStack(spacing: 14) {
                    CPChip(label: Labelled(t.kind, t.tone)).frame(width: 118, alignment: .leading)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(t.title).font(SF.font(13, .medium)).lineLimit(1)
                        Text(t.meta).font(SF.font(12)).foregroundStyle(SF.muted).lineLimit(1)
                    }
                    Spacer()
                    Button(t.button) { stores.route = t.go }.buttonStyle(SecondaryButtonStyle(height: 26))
                }
                .padding(.horizontal, 20)
                .padding(.vertical, 12)
            }
        }
    }

    @ViewBuilder private var recent: some View {
        let shown: Set<String> = ["denied", "approval_required", "failed", "suspended", "approved", "rejected", "would_deny", "would_need_approval"]
        let events = (control.activity?.events ?? []).filter { shown.contains($0.outcome) }.prefix(5)
        CPSection(title: "Recent policy events") {
            Button("All activity") { stores.route = .control(.activity) }.buttonStyle(SecondaryButtonStyle(height: 26))
        } content: {
            if events.isEmpty {
                Divider()
                Text("No denials, holds or decisions yet.").font(SF.font(13)).foregroundStyle(SF.muted).padding(20)
            } else {
                ActivityRows(events: Array(events))
            }
        }
    }
}

/// The control plane while it's off: what it does, and turning it on.
struct ControlOffScreen: View {
    @Environment(Stores.self) private var stores
    @State private var choice: EnforcementMode = .watch
    @State private var busy = false

    var body: some View {
        CPPage(title: "Control plane", detail: "See what your agents do, decide what they may do, and keep a record of it. It's off, so nothing is checked yet.") {
            VStack(alignment: .leading, spacing: 10) {
                point("checkmark.shield", "Policies at the tool-call boundary", "Every command an agent runs is checked before it runs: allowed, held for your OK, or blocked.")
                point("person.crop.circle.badge.checkmark", "Agents and owners", "Every agent on your machines, who owns it, and suspending one that misbehaves.")
                point("list.bullet.rectangle", "Activity and an audit log", "What each agent did and what the policies decided, in a log nobody can quietly edit.")
            }
            .padding(20)
            .card(cornerRadius: 12)
            Text("How careful should agents be?").font(SF.font(17, .semibold)).padding(.top, 4)
            VStack(spacing: 10) {
                ForEach(EnforcementMode.choices) { mode in option(mode) }
            }
            HStack {
                Text(stores.fleet.isOwner ? "You can change it any time under Policies." : "An org owner turns it on.")
                    .font(SF.font(13)).foregroundStyle(SF.muted)
                Spacer()
                Button(busy ? "Turning on…" : "Turn on") {
                    busy = true
                    Task {
                        await stores.fleet.setEnforcement(choice)
                        busy = false
                    }
                }
                .buttonStyle(PrimaryButtonStyle())
                .disabled(busy || !stores.fleet.isOwner)
            }
        }
    }

    private func point(_ symbol: String, _ title: String, _ detail: String) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: symbol).font(.system(size: 14)).foregroundStyle(SF.muted).frame(width: 20).padding(.top, 1)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(SF.font(13.5, .medium))
                Text(detail).font(SF.font(13)).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func option(_ mode: EnforcementMode) -> some View {
        let on = choice == mode
        return Button {
            choice = mode
        } label: {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: on ? "largecircle.fill.circle" : "circle").font(.system(size: 15)).foregroundStyle(on ? SF.ink : SF.faint).padding(.top, 2)
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 8) {
                        Text(mode.title).font(SF.font(14.5, .semibold)).foregroundStyle(SF.ink)
                        if mode == .watch { CPChip(label: Labelled("Recommended to start", .ok), dot: false) }
                    }
                    Text(mode.detail).font(SF.font(13)).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(SF.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(on ? SF.ink : SF.border, lineWidth: on ? 2 : 1))
            .contentShape(RoundedRectangle(cornerRadius: 12))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? [.isSelected] : [])
    }
}
