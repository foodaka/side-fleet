import SidefleetKit
import SwiftUI
import WebKit

// Pages a tool showed (show_html: a mockup, a chart, a report), live under its line in the narration, as
// on the web page.

/// Fetches pages from the control plane, which needs auth, and keeps them: they never change.
@MainActor
private enum PageCache {
    static var pages: [String: String] = [:]
}

/// One page: its title, and the page itself, as tall as it is up to a limit. Tapping it opens it full screen.
struct PageCard: View {
    var ref: PageRef
    @Environment(Stores.self) private var stores
    @State private var html: String?
    /// Why it couldn't be shown. Nothing is kept, so the next time it's on screen it tries again.
    @State private var failure: String?
    @State private var height: CGFloat = 300
    @State private var open = false

    var body: some View {
        VStack(spacing: 0) {
            Button { open = true } label: {
                HStack(spacing: 9) {
                    Image(systemName: "macwindow").foregroundStyle(SF.muted)
                    Text(ref.title).fontWeight(.medium).foregroundStyle(SF.ink).lineLimit(1)
                    Spacer(minLength: 8)
                    Image(systemName: "arrow.up.left.and.arrow.down.right").font(.footnote.weight(.medium)).foregroundStyle(SF.muted)
                }
                .font(.subheadline)
                .padding(.horizontal, 14)
                .frame(minHeight: SF.touch)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(html == nil)
            .accessibilityHint("Opens the page full screen")
            .accessibilityIdentifier("page-card")
            Rectangle().fill(SF.border).frame(height: 1)
            content
        }
        .background(SF.card)
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(SF.border))
        .task(id: ref.id) { await load() }
        .fullScreenCover(isPresented: $open) { if let html { PageFullScreen(title: ref.title, html: html) } }
    }

    @ViewBuilder private var content: some View {
        if let html {
            // Scrolling belongs to the thread: the page takes taps only when it's open.
            PageWebView(html: html) { height = min(440, max(140, $0)) }
                .frame(height: height)
                .allowsHitTesting(false)
                .contentShape(Rectangle())
                .onTapGesture { open = true }
                .accessibilityHidden(true)
        } else if let failure {
            Label(failure, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(SF.muted).frame(maxWidth: .infinity, alignment: .leading).padding(14)
        } else {
            Rectangle().fill(SF.fill).frame(height: 180).overlay(ProgressView())
        }
    }

    private func load() async {
        if let cached = PageCache.pages[ref.id] {
            html = cached
            return
        }
        do {
            let text = try await stores.api.page(ref.id)
            PageCache.pages[ref.id] = text
            html = text
            failure = nil
        } catch {
            if Task.isCancelled { return }
            failure = (error as? APIError)?.httpStatus == 404 ? "Page not found" : "Could not load the page"
        }
    }
}

/// The page on its own, as big as the phone. It can be pinched and turned sideways.
struct PageFullScreen: View {
    var title: String
    var html: String
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            PageWebView(html: html, zooms: true)
                .ignoresSafeArea(edges: .bottom)
                .navigationTitle(title)
                .navigationBarTitleDisplayMode(.inline)
                .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close", systemImage: "xmark") { dismiss() } } }
        }
        .tint(SF.ink)
    }
}

/// A page in a web view that keeps no website data and goes nowhere: only the page itself and links within
/// it load. Its content can't make requests (see `PageHTML.csp`).
struct PageWebView: UIViewRepresentable {
    var html: String
    var zooms = false
    /// Hears how tall the page is once it has loaded.
    var onHeight: ((CGFloat) -> Void)?

    init(html: String, zooms: Bool = false, onHeight: ((CGFloat) -> Void)? = nil) {
        self.html = html
        self.zooms = zooms
        self.onHeight = onHeight
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.allowsInlineMediaPlayback = true
        let view = WKWebView(frame: .zero, configuration: config)
        view.navigationDelegate = context.coordinator
        view.uiDelegate = context.coordinator
        view.scrollView.isScrollEnabled = zooms
        view.allowsLinkPreview = false
        context.coordinator.onHeight = onHeight
        context.coordinator.load(html, in: view)
        return view
    }

    func updateUIView(_ view: WKWebView, context: Context) {
        context.coordinator.onHeight = onHeight
        if context.coordinator.loaded != html { context.coordinator.load(html, in: view) }
    }

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate {
        var loaded: String?
        var onHeight: ((CGFloat) -> Void)?

        func load(_ html: String, in view: WKWebView) {
            loaded = html
            // Without a viewport a page lays out at desktop width and shrinks to nothing on a phone. It goes
            // right after the policy, so the doctype stays first and the page's own, coming later, wins.
            var framed = PageHTML.framed(html)
            if let r = framed.range(of: PageHTML.csp + "\">") {
                framed.insert(contentsOf: "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">", at: r.upperBound)
            }
            view.loadHTMLString(framed, baseURL: nil)
        }

        /// The page itself (`about:blank`) and its own anchors; anything else is refused.
        func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
            decisionHandler(action.request.url?.scheme == "about" ? .allow : .cancel)
        }

        /// `window.open` and `target="_blank"` open nothing.
        func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for action: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? { nil }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            measure(webView)
            // Web fonts and images can change it after the load.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) { [weak self, weak webView] in
                guard let self, let webView else { return }
                self.measure(webView)
            }
        }

        private func measure(_ webView: WKWebView) {
            guard onHeight != nil else { return }
            webView.evaluateJavaScript("document.documentElement.scrollHeight") { [weak self] value, _ in
                MainActor.assumeIsolated {
                    if let h = (value as? NSNumber)?.doubleValue, h.isFinite { self?.onHeight?(CGFloat(h)) }
                }
            }
        }
    }
}
