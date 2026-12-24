import SidefleetKit
import SwiftUI

/// "Sign in to Claude Code on studio" when you may, and always the command to run there.
struct SignInActions: View {
    var target: SignInTarget
    @Environment(Stores.self) private var stores

    private var canStart: Bool {
        SignInRules.canStart(stores.fleet.workers.first { $0.id == target.workerID }, agent: target.agent, isOrgOwner: stores.fleet.isOwner)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if canStart { Button("Sign in from here") { stores.signInTarget = target }.buttonStyle(PrimaryButtonStyle(compact: true)).accessibilityIdentifier("sign-in-agent") }
            HStack(spacing: 4) {
                Text(LocalizedStringKey(canStart ? SignInRules.manual(target) : "Run `\(SignInRules.command(target.agent))` on \(target.machine)")).font(.footnote).foregroundStyle(SF.muted)
                CopyButton(text: { SignInRules.command(target.agent) })
            }
        }
    }
}

struct SignedOutBanner: View {
    var target: SignInTarget

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Label("\(Format.agentName(target.agent)) is signed out on \(target.machine), so it takes no tasks there.", systemImage: "key.fill").font(.subheadline).foregroundStyle(SF.ink)
            SignInActions(target: target)
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SF.queueSoft, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
    }
}

/// Signing an agent in on a machine, from the phone: the machine runs the agent's own sign-in and passes it here.
struct SignInAgentSheet: View {
    var target: SignInTarget
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @State private var model: SignInModel?
    @FocusState private var focused: Bool

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    Text("\(target.machine) runs \(Format.agentName(target.agent))’s own sign-in and passes it here. Sidefleet never sees or stores the credentials.").font(.subheadline).foregroundStyle(SF.muted)
                    if let model { steps(model) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(20)
            }
            .background(SF.background.ignoresSafeArea())
            .navigationTitle("Sign in \(Format.agentName(target.agent))")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(model?.finished == true ? "Done" : "Cancel") {
                        Task {
                            if model?.finished != true { await model?.cancel() }
                            await stores.fleet.refresh()
                        }
                        dismiss()
                    }
                }
            }
        }
        .interactiveDismissDisabled(model?.finished == false)
        .presentationDetents([.medium, .large])
        .onAppear {
            guard model == nil else { return }
            // Opened by a tap, not by itself: leaving the app without being asked is a surprise on a phone.
            let m = SignInModel(target: target, api: stores.api) { _ in }
            model = m
            m.start()
        }
    }

    @ViewBuilder private func steps(_ model: SignInModel) -> some View {
        let state = model.state
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            if !model.finished { ProgressView().controlSize(.small) } else {
                Image(systemName: state == "done" ? "checkmark.circle.fill" : "exclamationmark.triangle.fill").foregroundStyle(state == "done" ? SF.ok : SF.err)
            }
            Text(state == "link" ? "Sign in on its page, then come back here." : model.headline).font(.headline).foregroundStyle(SF.ink)
        }
        .onChange(of: state) { _, s in if s == "done" { Haptics.success() } else if s == "failed" { Haptics.error() } }
        if let code = model.session?.userCode, !model.finished {
            HStack {
                Text("Enter this code there").font(.subheadline).foregroundStyle(SF.muted)
                Spacer()
                Text(code).font(.mono(.title3, .bold)).textSelection(.enabled)
                CopyButton(text: { code })
            }
        }
        if let link = model.link, !model.finished {
            Button("Open the sign-in page", systemImage: "arrow.up.right.square") { if !stores.isDemo { openURL(link) } }.buttonStyle(PrimaryButtonStyle(wide: true))
        }
        if state == "needs_code" {
            @Bindable var m = model
            VStack(alignment: .leading, spacing: 8) {
                Text("Then paste the code the page shows").font(.subheadline).foregroundStyle(SF.muted)
                HStack(spacing: 8) {
                    TextField("Code", text: $m.code).font(.mono(.body)).textInputAutocapitalization(.never).autocorrectionDisabled().submitLabel(.send).focused($focused).onSubmit { Task { await model.send() } }.accessibilityIdentifier("sign-in-code")
                    PasteButton(payloadType: String.self) { s in Task { @MainActor in model.code = s.first ?? "" } }.labelStyle(.iconOnly).buttonBorderShape(.capsule).tint(SF.muted).controlSize(.small)
                }
                .padding(.horizontal, 16).frame(minHeight: 52).card(cornerRadius: 16)
                Button(model.sending ? "Sending…" : "Send the code") { Task { await model.send() } }.buttonStyle(PrimaryButtonStyle(wide: true)).disabled(!model.canSend).accessibilityIdentifier("send-code")
            }
        }
        if state == "failed" { Button("Try again") { model.start() }.buttonStyle(SecondaryButtonStyle(wide: true)) }
    }
}
