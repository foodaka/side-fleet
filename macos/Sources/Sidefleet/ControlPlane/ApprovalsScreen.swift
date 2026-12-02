import SidefleetKit
import SwiftUI

/// Actions held at the execution boundary until someone allowed to approve decides.
struct ApprovalsScreen: View {
    @Environment(Stores.self) private var stores
    @State private var tab = "pending"

    private var control: ControlStore { stores.control }

    var body: some View {
        CPPage(title: "Approvals", detail: "Actions held at the execution boundary until someone allowed to approve decides. Nothing runs while it waits.") {
            CPTabs(tabs: [("pending", "Pending (\(control.pending?.pending ?? 0))"), ("resolved", "Resolved (\(control.pending?.resolved ?? 0))")],
                   selection: $tab)
            if tab == "pending" { pending } else { resolved }
        }
        .task(id: stores.fleet.org?.id) {
            while !Task.isCancelled {
                await control.loadApprovals()
                try? await Task.sleep(for: .seconds(5))
            }
        }
    }

    @ViewBuilder private var pending: some View {
        if let page = control.pending {
            if page.approvals.isEmpty {
                CPEmpty(symbol: "checkmark.shield", title: "Nothing is waiting on you",
                        detail: "When a policy holds a command, it waits here for your OK. To see one, turn on Balanced and run a task that pushes to main or queries production.")
            } else {
                VStack(spacing: 12) {
                    ForEach(page.approvals) { a in PendingApprovalCard(approval: a) }
                }
            }
        } else {
            ProgressView().frame(maxWidth: .infinity).padding(40)
        }
    }

    @ViewBuilder private var resolved: some View {
        if let page = control.resolved {
            if page.approvals.isEmpty {
                CPEmpty(symbol: "clock.arrow.circlepath", title: "No decisions yet", detail: "Approved, rejected, expired and cancelled requests are kept here.")
            } else {
                VStack(spacing: 0) {
                    HStack(spacing: 14) {
                        Text("Agent").frame(width: 170, alignment: .leading)
                        Text("Requested action").frame(maxWidth: .infinity, alignment: .leading)
                        Text("Decision").frame(width: 110, alignment: .leading)
                        Text("Decided by").frame(width: 190, alignment: .leading)
                    }
                    .font(SF.font(11.5, .medium))
                    .foregroundStyle(SF.muted)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 9)
                    ForEach(page.approvals) { a in
                        Divider()
                        HStack(alignment: .top, spacing: 14) {
                            // The agent's name in full: it wraps rather than being cut off.
                            Text(a.agent?.name ?? "Unknown agent").font(SF.font(13, .medium)).fixedSize(horizontal: false, vertical: true)
                                .frame(width: 170, alignment: .leading)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(a.title).font(SF.font(13))
                                Text(a.command).font(SF.mono(12)).foregroundStyle(SF.ink.opacity(0.85)).lineLimit(3).textSelection(.enabled).help(a.command)
                                HStack(spacing: 8) {
                                    if !a.shortDigest.isEmpty { Text(a.shortDigest).font(SF.mono(11.5)).foregroundStyle(SF.muted) }
                                    if let task = a.taskID {
                                        Button("Open the task") { stores.open(task) }.buttonStyle(LinkButtonStyle()).font(SF.font(11.5))
                                    }
                                }
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            CPChip(label: a.statusLabel).frame(width: 110, alignment: .leading)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(a.decidedBy ?? (a.status == "expired" ? "Nobody (the wait ran out)" : "Sidefleet")).font(SF.font(13)).fixedSize(horizontal: false, vertical: true)
                                if let how = a.how { Text(how).font(SF.font(11.5)).foregroundStyle(SF.ink.opacity(0.8)).fixedSize(horizontal: false, vertical: true) }
                                Text(CPTime.clock(a.decidedAt)).font(SF.font(11.5)).foregroundStyle(SF.muted)
                            }
                            .frame(width: 190, alignment: .leading)
                        }
                        .padding(.horizontal, 16)
                        .padding(.vertical, 10)
                    }
                }
                .card(cornerRadius: 12)
            }
        } else {
            ProgressView().frame(maxWidth: .infinity).padding(40)
        }
    }
}

/// One held action: who asks, exactly what, why it needs an OK, and the decision.
private struct PendingApprovalCard: View {
    var approval: ControlApproval
    @Environment(Stores.self) private var stores
    @State private var choosing: ApprovalChoice?

    var body: some View {
        let a = approval
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .center, spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 8) {
                        if let agent = a.agent {
                            Button(agent.name) { stores.route = .control(.agent(agent.id)) }
                                .buttonStyle(LinkButtonStyle(color: SF.ink, hoverColor: SF.muted))
                                .font(SF.font(13.5, .semibold))
                        }
                        if let runtime = a.runtimeNote { Text(runtime).font(SF.font(12)).foregroundStyle(SF.muted) }
                    }
                    Text("Owner \(a.owner ?? "Unassigned") · requested \(Format.ago(a.createdAt, now: stores.fleet.now))")
                        .font(SF.font(12)).foregroundStyle(SF.muted)
                }
                Spacer()
                HStack(spacing: 5) {
                    Image(systemName: "clock").font(.system(size: 11))
                    Text("Expires \(Format.until(a.expiresAt, now: stores.fleet.now))").font(SF.font(12, .medium))
                }
                .foregroundStyle(SF.queueInk)
                .padding(.horizontal, 9)
                .frame(height: 22)
                .background(SF.queueSoft, in: Capsule())
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 14)
            Divider()
            VStack(alignment: .leading, spacing: 12) {
                Text(a.title).font(SF.font(15, .semibold))
                Text(a.command)
                    .font(SF.mono(12))
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .background(SF.code, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(SF.border))
                if !a.shortDigest.isEmpty {
                    HStack(alignment: .top, spacing: 6) {
                        Image(systemName: "lock").font(.system(size: 11)).padding(.top, 1)
                        Text("Approval is bound to this exact action, digest \(a.shortDigest). If the agent changes the command, it has to ask again.")
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .font(SF.font(12))
                    .foregroundStyle(SF.muted)
                }
                HStack(alignment: .top, spacing: 14) {
                    fact("Task", a.task.isEmpty ? "None" : a.task, nil, link: a.taskID)
                    fact("Repository · branch", a.repo.isEmpty ? "No repository" : a.repoLabel, a.branch.isEmpty ? nil : a.branch, mono: true, full: a.repo)
                    fact("Tool", a.tool, a.toolName == a.tool ? nil : a.toolName, mono: true)
                    if let p = a.policy {
                        fact("Why it needs approval", p.name, p.scopeLabel)
                    } else {
                        fact("Why it needs approval", "Ask me", "The task runs with \"Ask me\", so tool calls it would refuse come here")
                    }
                }
            }
            .padding(20)
            Divider()
            // The note and the choices on one line when they fit; else the choices on a line of
            // their own, rather than cut short.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    footerNote(a)
                    Spacer()
                    choices(a)
                }
                VStack(alignment: .leading, spacing: 10) {
                    footerNote(a)
                    HStack(spacing: 8) { choices(a) }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 20)
            .padding(.vertical, 12)
            .background(SF.fill.opacity(0.6))
        }
        .card(cornerRadius: 12)
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private func footerNote(_ a: ControlApproval) -> some View {
        HStack(spacing: 8) {
            Text(a.canDecide ? "You can decide this." : "Only org owners and the agent's owner can decide this.")
                .font(SF.font(12)).foregroundStyle(SF.muted)
            if let task = a.taskID {
                Button("Open the task") { stores.open(task) }.buttonStyle(LinkButtonStyle()).font(SF.font(12))
            }
        }
        .fixedSize()
    }

    @ViewBuilder private func choices(_ a: ControlApproval) -> some View {
        if a.canDecide {
            // The same choices as the task's thread.
            ApprovalChoiceButtons(choices: a.choices(isOwner: stores.fleet.isOwner), held: a.kind == "policy", busy: choosing, height: 30) { c in
                choosing = c
                Task {
                    switch c {
                    case .approve: await stores.control.decide(a, approve: true)
                    case .deny: await stores.control.decide(a, approve: false)
                    case .always(let scope): await stores.control.alwaysAllow(a, scope: scope)
                    }
                    choosing = nil
                }
            }
            .fixedSize()
        }
    }

    private func fact(_ label: String, _ value: String, _ note: String?, mono: Bool = false, full: String? = nil, link: String? = nil) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(SF.font(11.5)).foregroundStyle(SF.muted)
            if let link {
                Button { stores.open(link) } label: {
                    Text(value).font(SF.font(13)).underline().lineLimit(3).multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true)
                }
                .buttonStyle(.plain)
                .help("Open the task")
            } else {
                Text(value).font(mono ? SF.mono(12.5) : SF.font(13)).lineLimit(3).fixedSize(horizontal: false, vertical: true)
                    .help(full ?? value)
                    .textSelection(.enabled)
            }
            if let note { Text(note).font(SF.font(11.5)).foregroundStyle(SF.muted).lineLimit(2) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
