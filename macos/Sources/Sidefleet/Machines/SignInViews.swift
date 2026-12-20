import AppKit
import SidefleetKit
import SwiftUI

// A machine's agent whose sign-in expired: what's wrong and what to run, a button that signs
// it in from the app (the machine runs the agent's own sign-in and relays it), and the
// manual way. Shown on Machines, in a task that waits for it, and in the bell.

/// "Sign in to Claude Code on studio" when you may, Claude Code's one-year sign-in where the
/// machine can keep one, and the command to run there (unless a one-year token is what stopped
/// working: then the command wouldn't help).
struct SignInActions: View {
    var target: SignInTarget
    var compact = false
    @Environment(Stores.self) private var stores

    private var worker: Worker? { stores.fleet.workers.first { $0.id == target.workerID } }
    private var canStart: Bool { SignInRules.canStart(worker, agent: target.agent, isOrgOwner: stores.fleet.isOwner) }
    private var canKeep: Bool { !compact && target.agent == .claude && SignInRules.canKeep(worker, isOrgOwner: stores.fleet.isOwner) }
    private var viaToken: Bool { target.agent == .claude && worker?.capabilities.claudeToken != nil }

    var body: some View {
        FlowRow(spacing: 8, lineSpacing: 8) {
            if canStart {
                Button(SignInRules.button(target)) { stores.signInTarget = target.with(.login) }
                    .buttonStyle(PrimaryButtonStyle(height: compact ? 26 : 30))
            }
            if canKeep {
                Button(SignInRules.keepButton) { stores.signInTarget = target.with(.longLived) }
                    .buttonStyle(SecondaryButtonStyle(height: 30))
            }
            if !viaToken {
                ManualSignIn(target: target.with(.login))
            } else if !canStart {
                Text("Its one-year sign-in stopped working").font(SF.font(12.5)).foregroundStyle(SF.muted)
            }
        }
    }
}

/// "Or run `claude auth login` on studio", with a copy button.
struct ManualSignIn: View {
    var target: SignInTarget
    @State private var copied = false

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(LocalizedStringKey(SignInRules.manualText(target)))
                .font(SF.font(12.5))
                .foregroundStyle(SF.muted)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            Button(copied ? "Copied" : "Copy") {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(SignInRules.manualCommand(target), forType: .string)
                copied = true
                Task {
                    try? await Task.sleep(for: .seconds(1.5))
                    copied = false
                }
            }
            .buttonStyle(SecondaryButtonStyle(height: 24))
            .fixedSize()
            .accessibilityLabel("Copy \(SignInRules.manualCommand(target))")
        }
    }
}

/// The banner on Machines for one signed-out agent.
struct SignedOutBanner: View {
    var target: SignInTarget
    @Environment(Stores.self) private var stores

    /// Claude Code runs with a one-year token there, so it is that token that stopped working.
    private var viaToken: Bool {
        target.agent == .claude && stores.fleet.workers.first { $0.id == target.workerID }?.capabilities.claudeToken != nil
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: "key").foregroundStyle(SF.queueInk)
                Text(LocalizedStringKey(viaToken ? SignInRules.tokenStopped(target.machine) : SignInRules.banner(target)))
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

/// On a machine's card: Claude Code's one-year sign-in, whose it is and until when, with Remove;
/// or, where the machine could keep one, the offer.
struct ClaudeTokenRow: View {
    var worker: Worker
    @Environment(Stores.self) private var stores

    private var canKeep: Bool { worker.online && SignInRules.canKeep(worker, isOrgOwner: stores.fleet.isOwner) }

    var body: some View {
        if worker.capabilities.agents?.claude != nil {
            if let token = worker.capabilities.claudeToken {
                let row = SignInRules.tokenRow(token)
                HStack(alignment: .center, spacing: 12) {
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Image(systemName: "key").font(.system(size: 11)).foregroundStyle(SF.muted)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(LocalizedStringKey(row.title)).foregroundStyle(token.removable ? SF.ink : SF.muted)
                            if !row.detail.isEmpty {
                                Text(row.detail).foregroundStyle(SF.muted)
                                    .help("A token from `claude setup-token` lasts a year from when it was made")
                            }
                        }
                        .fixedSize(horizontal: false, vertical: true)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    if canKeep, token.removable {
                        Button("Remove") { stores.signInTarget = SignInTarget(worker: worker, agent: .claude, mode: .signOut) }
                            .buttonStyle(SecondaryButtonStyle(height: 26))
                            .fixedSize()
                            .accessibilityLabel("Remove Claude Code’s one-year sign-in from \(worker.displayName)")
                    }
                }
                .font(SF.font(12))
            } else if canKeep, !worker.isSignedOut(.claude) {
                Button {
                    stores.signInTarget = SignInTarget(worker: worker, agent: .claude, mode: .longLived)
                } label: {
                    Label(SignInRules.keepOffer, systemImage: "key")
                }
                .buttonStyle(.plain)
                .font(SF.font(12))
                .foregroundStyle(SF.muted)
            }
        }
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

/// Signing an agent in on a machine, from the app. Claude Code's one-year sign-in, and removing
/// it, say what they do first and start on the go-ahead.
struct SignInSheet: View {
    var target: SignInTarget
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var model: SignInModel?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if let model {
                let t = model.target
                VStack(alignment: .leading, spacing: 4) {
                    Text(SignInRules.title(t)).font(SF.font(17, .semibold))
                    Text(SignInRules.intro(t, token: model.token))
                        .font(SF.font(13))
                        .foregroundStyle(SF.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if model.awaitingGoAhead {
                    points(t.mode == .longLived ? SignInRules.keepPoints(t) : SignInRules.removePoints(t, token: model.token))
                    if t.mode == .longLived, let token = model.token {
                        Text(SignInRules.replaces(t, token: token)).font(SF.font(13)).foregroundStyle(SF.muted)
                    }
                } else {
                    content(model)
                }
                if t.mode != .signOut, !model.awaitingGoAhead, model.state != "done" {
                    Divider()
                    ManualSignIn(target: t)
                }
                HStack(spacing: 8) {
                    Spacer()
                    buttons(model)
                }
            }
        }
        .padding(22)
        .frame(width: 500)
        .onAppear {
            if model == nil { open(target) }
        }
    }

    @ViewBuilder private func buttons(_ model: SignInModel) -> some View {
        let t = model.target
        if model.awaitingGoAhead {
            Button("Cancel") { close() }
                .buttonStyle(SecondaryButtonStyle())
                .keyboardShortcut(.cancelAction)
            if t.mode == .longLived {
                Button("Continue to sign in") { model.begin() }
                    .buttonStyle(PrimaryButtonStyle())
                    .keyboardShortcut(.defaultAction)
            } else {
                Button("Remove from \(t.machine)") { model.begin() }
                    .buttonStyle(SecondaryButtonStyle(tint: SF.errInk))
            }
        } else if model.finished {
            if model.state == "failed" {
                Button("Try again") { model.start() }.buttonStyle(SecondaryButtonStyle())
            }
            if model.signedOutAfter, SignInRules.canStart(stores.fleet.workers.first { $0.id == t.workerID }, agent: t.agent, isOrgOwner: stores.fleet.isOwner) {
                Button("Sign in to \(Format.agentName(t.agent))") { open(t.with(.login)) }.buttonStyle(SecondaryButtonStyle())
            }
            Button("Done") { close() }.buttonStyle(PrimaryButtonStyle()).keyboardShortcut(.defaultAction)
        } else {
            Button("Cancel") {
                Task {
                    await model.cancel()
                    close()
                }
            }
            .buttonStyle(SecondaryButtonStyle())
            .keyboardShortcut(.cancelAction)
        }
    }

    private func points(_ lines: [String]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(lines, id: \.self) { line in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text("•").foregroundStyle(SF.muted)
                    Text(LocalizedStringKey(line)).fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .font(SF.font(13.5))
        .foregroundStyle(SF.ink)
    }

    @ViewBuilder private func content(_ model: SignInModel) -> some View {
        let state = model.state
        let attention = model.signedOutAfter
        if let note = model.replacingNote {
            Text(note).font(SF.font(13)).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true)
        }
        HStack(spacing: 8) {
            if !model.finished { ProgressView().controlSize(.small) }
            Image(systemName: attention ? "key" : state == "done" ? "checkmark.circle.fill" : state == "failed" ? "exclamationmark.triangle.fill" : "key")
                .foregroundStyle(attention ? SF.queueInk : state == "done" ? SF.ok : state == "failed" ? SF.errInk : SF.muted)
                .opacity(model.finished ? 1 : 0)
                .frame(width: model.finished ? nil : 0)
            Text(model.headline)
                .font(SF.font(13.5, .medium))
                .foregroundStyle(attention ? SF.queueInk : state == "failed" ? SF.errInk : SF.ink)
                .fixedSize(horizontal: false, vertical: true)
        }
        if model.target.mode == .longLived, state == "done" {
            Text("You can remove it from \(model.target.machine)’s card on Machines.").font(SF.font(12.5)).foregroundStyle(SF.muted)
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

    /// Start following `t`: the regular sign-in at once, the others on the go-ahead.
    private func open(_ t: SignInTarget) {
        // The demo's link goes nowhere: don't open a browser for it (the tour runs on CI).
        let demo = stores.isDemo
        let token = t.agent == .claude ? stores.fleet.workers.first { $0.id == t.workerID }?.capabilities.claudeToken : nil
        let m = SignInModel(target: t, api: stores.api, token: token) { url in
            if !demo { NSWorkspace.shared.open(url) }
        }
        model = m
        if t.mode == .login { m.start() }
    }

    private func close() {
        stores.signInTarget = nil
        Task { await stores.fleet.refresh() }
        dismiss()
    }
}
