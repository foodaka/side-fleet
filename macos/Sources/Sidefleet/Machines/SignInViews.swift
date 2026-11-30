import AppKit
import SidefleetKit
import SwiftUI

// A machine's agent whose sign-in expired: what's wrong and what to run, a button that signs
// it in from the app (the machine runs the agent's own sign-in and relays it), and the
// manual way. Shown on Machines, in a task that waits for it, and in the bell.

/// "Sign in to Claude Code on studio" when you may, and always the command to run there.
struct SignInActions: View {
    var target: SignInTarget
    var compact = false
    @Environment(Stores.self) private var stores

    private var canStart: Bool {
        SignInRules.canStart(stores.fleet.workers.first { $0.id == target.workerID }, agent: target.agent, isOrgOwner: stores.fleet.isOwner)
    }

    var body: some View {
        HStack(spacing: 8) {
            if canStart {
                Button(SignInRules.button(target)) { stores.signInTarget = target }
                    .buttonStyle(PrimaryButtonStyle(height: compact ? 26 : 30))
            }
            ManualSignIn(target: target)
        }
    }
}

/// "Or run `claude auth login` on studio", with a copy button.
struct ManualSignIn: View {
    var target: SignInTarget
    @State private var copied = false

    var body: some View {
        HStack(spacing: 6) {
            Text(LocalizedStringKey(SignInRules.manual(target)))
                .font(SF.font(12.5))
                .foregroundStyle(SF.muted)
                .textSelection(.enabled)
            Button(copied ? "Copied" : "Copy") {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(SignInRules.command(target.agent), forType: .string)
                copied = true
                Task {
                    try? await Task.sleep(for: .seconds(1.5))
                    copied = false
                }
            }
            .buttonStyle(SecondaryButtonStyle(height: 24))
            .accessibilityLabel("Copy \(SignInRules.command(target.agent))")
        }
    }
}

/// The banner on Machines for one signed-out agent.
struct SignedOutBanner: View {
    var target: SignInTarget

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: "key").foregroundStyle(SF.queueInk)
                Text(LocalizedStringKey(SignInRules.banner(target)))
                    .font(SF.font(13))
                    .foregroundStyle(SF.ink)
                    .fixedSize(horizontal: false, vertical: true)
            }
            SignInActions(target: target).padding(.leading, 22)
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SF.queueSoft, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SF.queue.opacity(0.35)))
    }
}

/// In a task's thread: it went back in the queue because its agent is signed out.
struct SignedOutRow: View {
    var notice: SignedOutNotice

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: "key").foregroundStyle(SF.queueInk)
                Text(notice.note).font(SF.font(13)).foregroundStyle(SF.ink).fixedSize(horizontal: false, vertical: true)
            }
            SignInActions(target: notice.target, compact: true).padding(.leading, 22)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SF.queueSoft.opacity(0.6), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .padding(.vertical, 4)
    }
}

/// Signing an agent in on a machine, from the app.
struct SignInSheet: View {
    var target: SignInTarget
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var model: SignInModel?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 4) {
                Text(SignInRules.button(target)).font(SF.font(17, .semibold))
                Text("\(target.machine) runs \(Format.agentName(target.agent))’s own sign-in and passes it here. Sidefleet never sees or stores the credentials.")
                    .font(SF.font(13))
                    .foregroundStyle(SF.muted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let model {
                content(model)
            }
            Divider()
            ManualSignIn(target: target)
            HStack {
                Spacer()
                if let model, model.finished {
                    if model.state == "failed" {
                        Button("Try again") { model.start() }.buttonStyle(SecondaryButtonStyle())
                    }
                    Button("Done") { close() }.buttonStyle(PrimaryButtonStyle()).keyboardShortcut(.defaultAction)
                } else {
                    Button("Cancel") {
                        Task {
                            await model?.cancel()
                            close()
                        }
                    }
                    .buttonStyle(SecondaryButtonStyle())
                    .keyboardShortcut(.cancelAction)
                }
            }
        }
        .padding(22)
        .frame(width: 500)
        .onAppear {
            if model == nil {
                // The demo's link goes nowhere: don't open a browser for it (the tour runs on CI).
                let demo = stores.isDemo
                let m = SignInModel(target: target, api: stores.api) { url in
                    if !demo { NSWorkspace.shared.open(url) }
                }
                model = m
                m.start()
            }
        }
    }

    @ViewBuilder private func content(_ model: SignInModel) -> some View {
        let state = model.state
        HStack(spacing: 8) {
            if !model.finished { ProgressView().controlSize(.small) }
            Image(systemName: state == "done" ? "checkmark.circle.fill" : state == "failed" ? "exclamationmark.triangle.fill" : "key")
                .foregroundStyle(state == "done" ? SF.ok : state == "failed" ? SF.errInk : SF.muted)
                .opacity(model.finished ? 1 : 0)
                .frame(width: model.finished ? nil : 0)
            Text(model.headline)
                .font(SF.font(13.5, .medium))
                .foregroundStyle(state == "failed" ? SF.errInk : SF.ink)
                .fixedSize(horizontal: false, vertical: true)
        }
        if model.link != nil, !model.finished {
            Button("Open the sign-in page again") { model.reopen() }.buttonStyle(SecondaryButtonStyle())
        }
        if let code = model.session?.userCode, !model.finished {
            VStack(alignment: .leading, spacing: 4) {
                Text("Enter this code on the sign-in page").font(SF.font(12)).foregroundStyle(SF.muted)
                Text(code).font(SF.mono(20)).textSelection(.enabled)
            }
        }
        if state == "needs_code" {
            VStack(alignment: .leading, spacing: 4) {
                Text("Paste the code the sign-in page shows").font(SF.font(12)).foregroundStyle(SF.muted)
                HStack {
                    TextField("", text: Binding(get: { model.code }, set: { model.code = $0 }))
                        .textFieldStyle(.roundedBorder)
                        .font(SF.mono(13))
                        .accessibilityLabel("Paste the code the sign-in page shows")
                        .onSubmit { Task { await model.send() } }
                    Button(model.sending ? "Sending…" : "Send") { Task { await model.send() } }
                        .buttonStyle(PrimaryButtonStyle())
                        .disabled(!model.canSend)
                }
            }
        }
    }

    private func close() {
        stores.signInTarget = nil
        Task { await stores.fleet.refresh() }
        dismiss()
    }
}
