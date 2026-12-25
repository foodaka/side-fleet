import SidefleetKit
import SwiftUI
import WebKit

/// The way in: the hosted control plane with GitHub, or your own by its address and key. Or a look around first.
struct SignInScreen: View {
    var session: AppSession
    @State private var address = ""
    @State private var ownServer = false
    @State private var methods: AuthMethods?
    @State private var checked: URL?
    @State private var checking = false
    @State private var error: String?
    /// Why this screen is up when something was saved: the control plane no longer takes it.
    @State private var stale: String?
    @State private var key = ""
    @State private var busy = false
    @State private var github: GitHubLogin?
    @FocusState private var focus: Field?

    private enum Field { case address, key }
    private struct GitHubLogin: Identifiable { var base: URL; var id: String { base.absoluteString } }
    private static let hosted = URL(string: "https://app.sidefleet.xyz")!

    private var parsed: URL? {
        var s = address.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty else { return nil }
        if !s.contains("://") { s = (Self.isPrivate(s) ? "http://" : "https://") + s }
        while s.hasSuffix("/") { s.removeLast() }
        guard let url = URL(string: s), url.host() != nil, ["http", "https"].contains(url.scheme ?? "") else { return nil }
        return url
    }

    private static func isPrivate(_ host: String) -> Bool {
        ["localhost", "127.", "10.", "192.168.", "100."].contains { host.hasPrefix($0) } || host.split(separator: ":").first.map { $0.hasSuffix(".local") } ?? false
    }

    /// Plain HTTP is normal on a tailnet or at home; on the open internet your key would travel in the clear.
    private var insecure: Bool {
        guard let url = parsed, url.scheme == "http", let host = url.host() else { return false }
        return !Self.isPrivate(host) && !host.hasSuffix(".ts.net")
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 30) {
                VStack(alignment: .leading, spacing: 18) {
                    LogoMark(size: ownServer ? 44 : 64, animated: checking || busy)
                    Text(ownServer ? "Connect to your server" : "Your coding agents,\nin your pocket").font((ownServer ? Font.title : .largeTitle).weight(.semibold)).foregroundStyle(SF.ink)
                    Text(ownServer ? "Where your `sidefleet serve` runs. The phone has to be able to reach it: over Tailscale, or on the same network." : "Start tasks on your own machines, watch them work, and answer when they need you. Your machines keep their own sign-ins; Sidefleet never sees an API key.")
                        .font(.body).foregroundStyle(SF.muted)
                }
                if ownServer { own.transition(.move(edge: .trailing).combined(with: .opacity)) } else { choices.transition(.move(edge: .leading).combined(with: .opacity)) }
                if !ownServer { problem }
            }
            .frame(maxWidth: 460, alignment: .leading)
            .padding(.horizontal, 24)
            .padding(.top, ownServer ? 24 : 48)
            .padding(.bottom, 24)
            .frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
        .scrollBounceBehavior(.basedOnSize)
        .background(SF.background.ignoresSafeArea())
        .animation(.snappy(duration: 0.3), value: ownServer)
        .animation(.snappy(duration: 0.3), value: methods)
        .onAppear(perform: explain)
        .sheet(item: $github) { login in
            GitHubSheet(base: login.base) { cookie in
                github = nil
                finish(url: login.base, credential: .session(cookie))
            }
        }
    }

    @ViewBuilder private var problem: some View {
        if let message = error ?? stale {
            Label(message, systemImage: "exclamationmark.circle").font(.subheadline).foregroundStyle(SF.errInk).accessibilityIdentifier("sign-in-error")
        }
    }

    private var choices: some View {
        VStack(spacing: 12) {
            Button(busy ? "Signing in…" : "Continue with GitHub") { github = GitHubLogin(base: Self.hosted) }
                .buttonStyle(PrimaryButtonStyle(wide: true))
                .disabled(busy)
            Button("Use my own server") {
                error = nil
                ownServer = true
                focus = .address
            }
            .buttonStyle(SecondaryButtonStyle(wide: true))
            .accessibilityIdentifier("own-server")
            Button("Look around with made-up data") { session.startDemo() }
                .font(.subheadline.weight(.medium))
                .foregroundStyle(SF.muted)
                .frame(minHeight: SF.touch)
                .accessibilityIdentifier("demo")
            Text("Sidefleet reads your GitHub login and email to make your account. It asks for no access to repositories.").font(.footnote).foregroundStyle(SF.faint).multilineTextAlignment(.center)
        }
    }

    private var own: some View {
        VStack(alignment: .leading, spacing: 16) {
            VStack(alignment: .leading, spacing: 7) {
                Text("Address").font(.footnote.weight(.semibold)).foregroundStyle(SF.muted)
                field {
                    TextField("sidefleet.example.com", text: $address)
                        .keyboardType(.URL).textContentType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
                        .submitLabel(.continue).focused($focus, equals: .address).onSubmit(check)
                        .accessibilityIdentifier("address")
                }
                if insecure {
                    Label("This address isn’t encrypted, so your key would travel in the clear. Use HTTPS or a private network.", systemImage: "lock.open").font(.footnote).foregroundStyle(SF.queueInk)
                }
            }
            // Over the button, where the keyboard can't cover it.
            problem
            if let methods, checked == parsed {
                if methods.github, let url = checked {
                    Button("Continue with GitHub") { github = GitHubLogin(base: url) }.buttonStyle(PrimaryButtonStyle(wide: true)).disabled(busy)
                }
                if methods.devKey { keyField(primary: !methods.github) }
                if !methods.github, !methods.devKey { Text("This control plane has no way in configured.").font(.subheadline).foregroundStyle(SF.errInk) }
            } else {
                Button(checking ? "Looking for it…" : "Continue", action: check).buttonStyle(PrimaryButtonStyle(wide: true)).disabled(parsed == nil || checking)
            }
            Button("Back") {
                error = nil
                stale = nil
                ownServer = false
            }
            .font(.subheadline.weight(.medium)).foregroundStyle(SF.muted).frame(maxWidth: .infinity, minHeight: SF.touch)
        }
        .onChange(of: address) { _, _ in error = nil }
    }

    private func keyField(primary: Bool) -> some View {
        VStack(alignment: .leading, spacing: 7) {
            Text("Developer key").font(.footnote.weight(.semibold)).foregroundStyle(SF.muted)
            field {
                SecureField("SIDEFLEET_DEV_KEY", text: $key).textContentType(.password).focused($focus, equals: .key).submitLabel(.go).onSubmit(submitKey).accessibilityIdentifier("dev-key")
                PasteButton(payloadType: String.self) { strings in
                    Task { @MainActor in if let s = strings.first { key = s.trimmingCharacters(in: .whitespacesAndNewlines) } }
                }
                .labelStyle(.iconOnly).buttonBorderShape(.capsule).tint(SF.muted).controlSize(.small)
            }
            Text("`sidefleet serve` printed it when it started. It’s also in `~/.sidefleet/server.env` on that machine, and it stays in this phone’s Keychain.").font(.footnote).foregroundStyle(SF.muted)
            Button(busy ? "Connecting…" : "Connect", action: submitKey)
                .buttonStyle(PrimaryButtonStyle(tint: primary ? SF.ink : SF.fill, foreground: primary ? SF.inkInverse : SF.ink, wide: true))
                .disabled(busy || key.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .padding(.top, 6)
        }
    }

    private func field<C: View>(@ViewBuilder _ content: () -> C) -> some View {
        HStack { content() }
            .font(.mono(.body))
            .padding(.horizontal, 16)
            .frame(minHeight: 52)
            .background(SF.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(SF.input))
    }

    /// Here because the control plane turned away what was saved: say so.
    private func explain() {
        let saved = session.savedURL
        switch session.rejectedCredential {
        case .devKey?: stale = "The saved key no longer works. Paste the current one."
        case .session?: stale = "Your GitHub sign-in has ended. Sign in again."
        case nil: stale = nil
        }
        if !saved.isEmpty, URL(string: saved)?.host() != Self.hosted.host() {
            address = saved
            ownServer = true
            check()
        }
    }

    private func check() {
        guard let url = parsed else { return }
        checking = true
        error = nil
        Task {
            defer { checking = false }
            do {
                methods = try await API.authMethods(at: url)
                checked = url
                if methods?.github == false, methods?.devKey == true { focus = .key }
            } catch {
                methods = nil
                checked = nil
                self.error = "Couldn’t reach \(url.host() ?? "that address"). If it’s on a private network, check that this phone is connected to it."
            }
        }
    }

    private func submitKey() {
        let k = key.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = checked, !k.isEmpty else { return }
        focus = nil
        finish(url: url, credential: .devKey(k))
    }

    private func finish(url: URL, credential: Credential) {
        busy = true
        error = nil
        stale = nil
        Task {
            defer { busy = false }
            do {
                try await session.signIn(url: url, credential: credential)
                Haptics.success()
            } catch APIError.unauthorized {
                Haptics.error()
                if case .session = credential {
                    error = "GitHub sign-in finished, but the control plane didn’t accept the session. Try again."
                } else {
                    error = "That key wasn’t accepted. Check SIDEFLEET_DEV_KEY on the control plane."
                }
            } catch {
                Haptics.error()
                self.error = error.localizedDescription
            }
        }
    }
}

/// GitHub's sign-in in a view of ours: the control plane finishes it by setting an httpOnly cookie on
/// itself, which only a view we own can read. Its store is thrown away afterwards.
private struct GitHubSheet: View {
    var base: URL
    var onSession: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var host = ""
    @State private var loading = true

    var body: some View {
        NavigationStack {
            SignInWebView(start: base.appending(path: "auth/github/login"), host: base.host() ?? "", at: $host, loading: $loading, onSession: onSession)
                .ignoresSafeArea(edges: .bottom)
                .overlay { if loading { ProgressView() } }
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                    // Whose page you're typing a password into.
                    ToolbarItem(placement: .principal) {
                        Label(host.isEmpty ? "Sign in" : host, systemImage: "lock.fill").labelStyle(.titleAndIcon).font(.subheadline.weight(.medium)).foregroundStyle(SF.muted)
                    }
                }
                .navigationBarTitleDisplayMode(.inline)
        }
        .interactiveDismissDisabled()
    }
}

private struct SignInWebView: UIViewRepresentable {
    var start: URL
    var host: String
    @Binding var at: String
    @Binding var loading: Bool
    var onSession: (String) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        let view = WKWebView(frame: .zero, configuration: config)
        view.navigationDelegate = context.coordinator
        view.load(URLRequest(url: start))
        return view
    }

    func updateUIView(_ view: WKWebView, context: Context) {}

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate {
        let parent: SignInWebView
        private var done = false

        init(_ parent: SignInWebView) { self.parent = parent }

        func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
            parent.at = webView.url?.host() ?? ""
            parent.loading = false
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            guard !done else { return }
            let host = parent.host
            webView.configuration.websiteDataStore.httpCookieStore.getAllCookies { [weak self] cookies in
                MainActor.assumeIsolated {
                    guard let self, !self.done, let c = cookies.first(where: { $0.name == "sf_session" && $0.domain.contains(host) }), !c.value.isEmpty else { return }
                    self.done = true
                    self.parent.onSession(c.value)
                }
            }
        }

        func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) { parent.loading = false }
    }
}
