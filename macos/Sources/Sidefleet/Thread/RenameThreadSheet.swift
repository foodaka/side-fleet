import SidefleetKit
import SwiftUI

/// Renames a thread, from its menu in the sidebar or on its screen. A port of
/// web/src/lib/sf/ui/RenameThreadDialog.svelte.
struct RenameThreadSheet: View {
    let target: ThreadRename
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var title = ""
    @State private var busy = false
    @FocusState private var focused: Bool

    private var typed: String? { ThreadTitle.typed(title) }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Rename thread").font(SF.font(15, .semibold))
            Text("Everyone who can see the thread sees the new name.")
                .font(SF.font(13))
                .lineSpacing(2)
                .foregroundStyle(SF.muted)
                .fixedSize(horizontal: false, vertical: true)
            TextField("Thread title", text: $title)
                .textFieldStyle(.roundedBorder)
                .focused($focused)
                .onSubmit(save)
                .onChange(of: title) { _, next in
                    // As long as a title the control plane keeps.
                    if next.count > ThreadTitle.maxChars { title = String(next.prefix(ThreadTitle.maxChars)) }
                }
                .accessibilityLabel("Thread title")
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.buttonStyle(SecondaryButtonStyle()).keyboardShortcut(.cancelAction)
                Button(busy ? "Saving…" : "Save", action: save)
                    .buttonStyle(PrimaryButtonStyle())
                    .keyboardShortcut(.defaultAction)
                    .disabled(busy || typed == nil || typed == target.title)
            }
        }
        .padding(20)
        .frame(width: 440)
        .onAppear {
            title = target.title
            focused = true
        }
    }

    private func save() {
        guard !busy, let next = typed, next != target.title else { return }
        busy = true
        Task {
            do {
                try await stores.fleet.renameThread(target.id, title: next)
                dismiss()
            } catch {
                stores.toasts.error("Could not rename the thread", error)
            }
            busy = false
        }
    }
}

extension View {
    /// A thread's title while its agent writes it again: it pulses (dims, with reduced motion).
    func retitling(_ active: Bool) -> some View { modifier(RetitlingPulse(active: active)) }
}

private struct RetitlingPulse: ViewModifier {
    var active: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @ViewBuilder func body(content: Content) -> some View {
        if active, !reduceMotion {
            content.phaseAnimator([1.0, 0.35]) { view, opacity in
                view.opacity(opacity)
            } animation: { _ in .easeInOut(duration: 0.8) }
        } else {
            content.opacity(active ? 0.5 : 1)
        }
    }
}

/// The two title items of a thread's menu: in the sidebar and beside the title on its screen.
struct ThreadTitleMenuItems: View {
    /// The thread's first run.
    let root: Run
    /// The agent its latest message runs with, if known.
    let latestAgent: AgentID?
    /// What it's called now, which the Rename sheet starts with.
    let shown: String
    /// Passed in, not read from the environment: menus are drawn apart from the view they belong to.
    let fleet: FleetStore
    let onRename: (ThreadRename) -> Void

    private var theirs: Bool { fleet.othersRun(root.createdBy) }

    var body: some View {
        if !theirs || fleet.isOwner {
            Button("Rename…") { onRename(ThreadRename(id: root.id, title: shown)) }
        }
        // It runs on the thread's own machine, so only its owner asks.
        if !theirs, ThreadTitle.writes(agent: root.agent, latest: latestAgent) {
            let going = fleet.retitling.contains(root.id)
            Button(going ? "Regenerating…" : "Regenerate Title") { Task { await fleet.regenerateTitle(root.id) } }
                .disabled(going)
        }
    }
}
