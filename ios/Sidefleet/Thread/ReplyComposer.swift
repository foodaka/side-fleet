import SidefleetKit
import SwiftUI

/// The reply box: one line at rest, everything else when you write.
struct ReplyComposer: View {
    var controller: ThreadController
    @Environment(Stores.self) private var stores
    @FocusState private var focused: Bool
    @State private var slash = SlashMenuModel()
    @State private var picking: Picking?
    /// A photo is on its way into the message, which waits for it.
    @State private var attaching = false

    private enum Picking: String, Identifiable { case agent, permission; var id: String { rawValue } }

    private var thread: ThreadStore { controller.thread }
    private var reply: ReplyModel { controller.reply }
    /// Short enough for the width; what a reply does is said underneath once you're writing.
    private var placeholder: String { reply.switching ? "Message \(Format.agentName(reply.agent))" : thread.live ? "Queue a message" : "Reply" }
    private var empty: Bool { reply.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    /// Room for the choices: while writing, or once something differs from last time.
    private var open: Bool { focused || !empty || !reply.images.isEmpty || reply.switching || !reply.perm.isEmpty }
    private var hosts: [Worker] { controller.host.map { [$0] } ?? [] }

    var body: some View {
        @Bindable var reply = controller.reply
        VStack(spacing: 8) {
            if slash.isOpen, focused { SlashSuggestions(menu: slash) { reply.text = SlashMenuModel.completion($0) } }
            VStack(alignment: .leading, spacing: 0) {
                AttachmentStrip(images: $reply.images).padding(.horizontal, 14).padding(.top, reply.images.isEmpty ? 0 : 12)
                HStack(alignment: .bottom, spacing: 0) {
                    AttachMenu(images: $reply.images, loading: $attaching)
                    TextField(placeholder, text: $reply.text, axis: .vertical)
                        .lineLimit(1...9)
                        .font(.body)
                        .focused($focused)
                        .padding(.vertical, 11)
                        .accessibilityLabel("Reply")
                        .accessibilityIdentifier("reply")
                    if !open, let context = thread.context { ContextRing(fill: context.fill, agent: context.agent) }
                    sendOrStop
                }
                if open { choices.transition(.opacity) }
            }
            .floating(in: RoundedRectangle(cornerRadius: 25, style: .continuous), interactive: false)
        }
        .padding(.horizontal, 10)
        .padding(.bottom, focused ? 8 : 4)
        .frame(maxWidth: 740)
        .animation(.snappy(duration: 0.22), value: open)
        .animation(.snappy(duration: 0.2), value: slash.isOpen)
        .onChange(of: reply.text) { _, _ in syncSlash() }
        .onChange(of: reply.agent) { _, _ in syncSlash() }
        .onChange(of: controller.focusReply) { _, _ in focused = true }
        .sheet(item: $picking) { p in
            switch p {
            case .agent:
                AgentSheet(agent: reply.agent, model: reply.model, effort: reply.effort, models: Format.machineModels(hosts, agent: reply.agent),
                           unavailable: { a in hosts.isEmpty || hosts.contains { $0.hasAgent(a) } ? nil : "Not on \(controller.machineName)" },
                           onAgent: { reply.pick(agent: $0) }, onModel: { reply.model = $0 }, onEffort: { reply.effort = $0 })
            case .permission:
                PermissionSheet(agent: reply.agent, selected: reply.replyPerm, sameAs: thread.current?.permissionMode) { reply.perm = $0 }
            }
        }
    }

    /// Who answers and what it may do.
    private var choices: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                ChoicePill(accessibility: "Agent and model") { picking = .agent } label: {
                    AgentIcon(agent: reply.agent, size: 13)
                    Text(Format.pickerModelName(reply.model, models: Format.machineModels(hosts, agent: reply.agent)) + (reply.effort.isEmpty ? "" : " · \(Format.effortName(agent: reply.agent, effort: reply.effort))"))
                }
                ChoicePill(accessibility: "Permissions") { picking = .permission } label: {
                    Image(systemName: "lock.shield").font(.caption)
                    Text(reply.replyPerm.isEmpty ? "Same permissions" : Format.permName(reply.replyPerm))
                }
                Spacer(minLength: 0)
                if let context = thread.context, context.agent == reply.agent { ContextRing(fill: context.fill, agent: context.agent) }
            }
            // Only when what happens isn't the obvious thing.
            if reply.switching || thread.live || thread.fresh {
                Text(reply.hint).font(.caption).foregroundStyle(SF.muted).padding(.horizontal, 6).padding(.bottom, 4)
            }
        }
        .padding(.horizontal, 10)
        .padding(.bottom, 6)
    }

    /// While it runs and the box is empty, Stop stands in for Send; a draft only gets Queue.
    @ViewBuilder private var sendOrStop: some View {
        if thread.live, empty {
            let stopping = reply.stopping || (thread.current?.stopRequested ?? false)
            Button { controller.askStop() } label: { Image(systemName: "stop.fill").font(.system(size: 13)) }
                .buttonStyle(RoundIconButtonStyle(background: SF.errSoft, foreground: SF.errInk))
                .disabled(stopping)
                .accessibilityLabel(stopping ? "Stopping" : "Stop")
                .accessibilityIdentifier("stop")
        } else {
            Button {
                controller.send()
                focused = false
            } label: {
                if reply.sending { ProgressView().tint(SF.inkInverse).controlSize(.small) } else { Image(systemName: "arrow.up") }
            }
            .buttonStyle(RoundIconButtonStyle())
            .disabled(!reply.canSend || attaching)
            .keyboardShortcut(.return, modifiers: .command)
            .accessibilityLabel(thread.live ? "Queue" : "Send")
            .accessibilityIdentifier("send")
        }
    }

    /// The menu after `/` lists what Claude Code offers on the thread's machine, in its repo.
    private func syncSlash() {
        slash.update(text: reply.text, worker: thread.machine, repo: controller.root?.repo ?? "", enabled: reply.agent == .claude, api: stores.api)
    }
}

/// A quiet pill that opens a choice.
struct ChoicePill<Label: View>: View {
    var accessibility: String
    var warning = false
    var action: () -> Void
    @ViewBuilder var label: () -> Label

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                label()
                Image(systemName: "chevron.down").font(.system(size: 8, weight: .bold)).opacity(0.45)
            }
            .font(.footnote.weight(.medium))
            .foregroundStyle(warning ? SF.errInk : SF.ink)
            .lineLimit(1)
            .padding(.horizontal, 11)
            .frame(minHeight: 34)
            .background(SF.ink.opacity(0.06), in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityHint(accessibility)
        .accessibilityAddTraits(.isButton)
    }
}

/// What Claude Code offers after a slash: the best matches, one tap to fill in.
struct SlashSuggestions: View {
    var menu: SlashMenuModel
    var onPick: (SlashCommand) -> Void

    var body: some View {
        Group {
            if menu.commands == nil {
                HStack(spacing: 10) {
                    ProgressView().controlSize(.small)
                    Text("Asking the machine for its skills…")
                }
                .font(.footnote).foregroundStyle(SF.muted).frame(maxWidth: .infinity, alignment: .leading).padding(14)
            } else if menu.matches.isEmpty {
                Text(menu.failed ? "Couldn’t get the machine’s skills." : "No skill matches.").font(.footnote).foregroundStyle(SF.muted).frame(maxWidth: .infinity, alignment: .leading).padding(14)
            } else {
                ScrollView {
                    VStack(spacing: 0) {
                        ForEach(menu.matches) { c in
                            Button {
                                Haptics.select()
                                onPick(c)
                            } label: {
                                VStack(alignment: .leading, spacing: 2) {
                                    HStack(spacing: 6) {
                                        Text("/\(c.name)").font(.mono(.subheadline, .medium)).foregroundStyle(SF.ink)
                                        Text(c.argumentHint).font(.mono(.caption)).foregroundStyle(SF.faint)
                                    }
                                    if !c.description.isEmpty { Text(c.description).font(.caption).foregroundStyle(SF.muted).lineLimit(1) }
                                }
                                .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
                                .padding(.horizontal, 14)
                            }
                            .buttonStyle(RowButtonStyle())
                        }
                    }
                    .padding(.vertical, 6)
                }
                .frame(maxHeight: 236)
                .fixedSize(horizontal: false, vertical: true)
                .scrollBounceBehavior(.basedOnSize)
            }
        }
        .floating(in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .transition(.move(edge: .bottom).combined(with: .opacity))
        .accessibilityIdentifier("slash")
    }
}
