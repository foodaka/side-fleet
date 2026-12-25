import SidefleetKit
import SwiftUI

/// A command an agent is holding for your OK, answered from the list. The whole command can be read here,
/// so nothing is approved unseen.
struct HeldCard: View {
    var approval: ControlApproval
    @Environment(Stores.self) private var stores
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var whole = false

    private var busy: ApprovalChoice? { stores.held.deciding[approval.id] }
    private var held: Bool { approval.kind == "policy" }
    private var choices: [ApprovalChoice] { approval.choices(isOwner: stores.fleet.isOwner) }
    private var agentName: String {
        // "Claude Code on mac-mini" names the machine too, which the row has no room for.
        let name = approval.agent?.name ?? "An agent"
        return name.components(separatedBy: " on ").first ?? name
    }
    private var asks: String {
        switch approval.toolName {
        case "Bash": "wants to run a command"
        case "Edit", "Write", "MultiEdit", "NotebookEdit": "wants to change a file"
        case "WebFetch", "WebSearch": "wants to use the web"
        default: "needs your OK"
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 11) {
            Button { if let id = approval.taskID { stores.open(id) } } label: { head }
                .buttonStyle(.plain)
                .allowsHitTesting(approval.taskID != nil)
            command
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if held, let policy = approval.policy {
                    Image(systemName: "shield.lefthalf.filled").accessibilityHidden(true)
                    Text(policy.name).accessibilityLabel("Held by the \(policy.name) rule")
                }
                Spacer(minLength: 8)
                if let expires = approval.expiresAt { TimeLeft(until: expires) }
            }
            .font(.footnote)
            .foregroundStyle(SF.queueInk)
            // Side by side, or on top of each other when the text is big.
            let row = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: 8)) : AnyLayout(HStackLayout(spacing: 8))
            row {
                if approval.shownInFull {
                    Button { choose(.approve) } label: {
                        Text(busy == .approve ? ApprovalChoice.approve.busyTitle : ApprovalChoice.approve.title(held: held)).frame(maxWidth: .infinity).lineLimit(1).minimumScaleFactor(0.7)
                    }
                    .buttonStyle(PrimaryButtonStyle(wide: true))
                    .accessibilityIdentifier("approve-\(approval.id)")
                } else if let id = approval.taskID {
                    // Only part of it fits here, and nothing is approved unseen.
                    Button { stores.open(id) } label: { Text("See it in full").frame(maxWidth: .infinity) }.buttonStyle(PrimaryButtonStyle(wide: true))
                }
                Button { choose(.deny) } label: {
                    Text(busy == .deny ? ApprovalChoice.deny.busyTitle : ApprovalChoice.deny.title(held: held)).frame(maxWidth: .infinity)
                }
                .buttonStyle(SecondaryButtonStyle(wide: true))
                more
            }
            .disabled(busy != nil)
        }
        .padding(14)
        .background(SF.card, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).strokeBorder(SF.queue.opacity(0.45)))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(agentName) \(asks)")
    }

    private var head: some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                StatusDot(status: .waiting).alignmentGuide(.firstTextBaseline) { $0[.bottom] + 1 }
                Text("\(agentName) \(asks)").font(.subheadline.weight(.semibold)).foregroundStyle(SF.ink).lineLimit(typeSize.isAccessibilitySize ? 3 : 1).minimumScaleFactor(0.85)
                Spacer(minLength: 0)
            }
            HStack(spacing: 6) {
                Text(approval.task.asTitle).lineLimit(1)
                if !approval.repo.isEmpty { RepoTag(repo: approval.repo).layoutPriority(1) }
            }
            .font(.footnote)
            .foregroundStyle(SF.muted)
        }
        .contentShape(Rectangle())
    }

    private var command: some View {
        Button { withAnimation(.snappy(duration: 0.2)) { whole.toggle() } } label: {
            Text(approval.command)
                .font(.mono(.footnote))
                .foregroundStyle(SF.ink.opacity(0.92))
                .lineLimit(whole ? nil : 4)
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .background(SF.code, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(approval.command)
        .accessibilityHint(whole ? "" : "Shows the whole command")
        .contextMenu { Button("Copy", systemImage: "doc.on.doc") { Clipboard.copy(approval.command) } }
    }

    private var more: some View {
        Menu {
            ForEach(choices, id: \.self) { c in
                if case .always = c, approval.shownInFull {
                    Button(c.title(held: held), systemImage: "checkmark.shield") { choose(c) }
                }
            }
            if let id = approval.taskID {
                Button("Open the task", systemImage: "arrow.right") { stores.open(id) }
            }
            Button("Copy the command", systemImage: "doc.on.doc") { Clipboard.copy(approval.command) }
        } label: {
            Image(systemName: "ellipsis").font(.body.weight(.medium)).foregroundStyle(SF.ink).frame(width: 46, height: 46).background(SF.fill, in: Circle())
        }
        .accessibilityLabel("More choices")
    }

    private func choose(_ c: ApprovalChoice) {
        Haptics.tap()
        Task {
            guard await stores.held.choose(approval, c) else { return }
            if c == .deny { Haptics.warning() } else { Haptics.success() }
            stores.offerNotifications()
        }
    }
}

/// How long before nobody answering means no.
struct TimeLeft: View {
    var until: Date

    var body: some View {
        LiveText { now in
            let left = max(0, until.timeIntervalSince(now))
            Text(left >= 60 ? "\(Int((left / 60).rounded(.up))) min left" : "\(Int(left.rounded(.up))) s left")
                .font(.caption)
                .monospacedDigit()
                .foregroundStyle(left < 120 ? SF.errInk : SF.muted)
        }
        .accessibilityHint("Denied automatically when the time runs out")
    }
}
