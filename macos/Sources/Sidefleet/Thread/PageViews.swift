import AppKit
import SidefleetKit
import SwiftUI
import WebKit

// Pages a tool showed (show_html: a mockup, a chart, a report), live under its line in the
// narration, as on the web page. Each opens in a sheet at desktop, tablet or phone width.

/// Fetches pages from the control plane, which needs auth, and keeps them: they never change.
@MainActor
final class PageCache {
    static let shared = PageCache()
    private var pages: [String: String] = [:]

    func html(_ id: String) -> String? { pages[id] }
    func store(_ id: String, _ html: String) { pages[id] = html }
}

struct PageCards: View {
    var pages: [PageRef]

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(pages) { PageCard(ref: $0) }
        }
    }
}

/// One page: its title and size, Open, and the page itself, as tall as it is up to a limit.
struct PageCard: View {
    var ref: PageRef
    @Environment(Stores.self) private var stores
    @State private var html: String?
    /// Why it couldn't be shown. Nothing is kept, so the next time it's on screen it tries again.
    @State private var failure: String?
    @State private var height: CGFloat = 360
    @State private var open = false

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Image(systemName: "macwindow").font(.system(size: 12)).foregroundStyle(SF.muted)
                Text(ref.title).font(SF.font(13, .medium)).foregroundStyle(SF.ink).lineLimit(1).truncationMode(.tail)
                Text(ref.size).font(SF.font(12)).foregroundStyle(SF.muted).fixedSize()
                Spacer(minLength: 8)
                Button {
                    open = true
                } label: {
                    Label("Open", systemImage: "arrow.up.left.and.arrow.down.right").font(SF.font(12))
                }
                .buttonStyle(.borderless)
                .disabled(html == nil)
                .help("Open the page full size")
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            Rectangle().fill(SF.border).frame(height: 1)
            content
        }
        .frame(maxWidth: SF.column, alignment: .leading)
        .background(SF.card)
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SF.border))
        .task(id: ref.id) { await load() }
        .onChange(of: stores.openPage) { _, id in openIfAsked(id) }
        .onChange(of: html) { _, _ in openIfAsked(stores.openPage) }
        .sheet(isPresented: $open) {
            if let html { PageSheet(title: ref.title, html: html) }
        }
    }

    @ViewBuilder private var content: some View {
        if let html {
            PageWebView(html: html) { height = min(560, max(160, $0)) }
                .frame(height: height)
        } else if let failure {
            Label(failure, systemImage: "exclamationmark.triangle")
                .font(SF.font(12))
                .foregroundStyle(SF.muted)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(12)
        } else {
            Rectangle().fill(SF.fill).frame(height: 220).overlay(ProgressView().controlSize(.small))
        }
    }

    /// The tour opens a page by asking for it.
    private func openIfAsked(_ id: String?) {
        guard id == ref.id, html != nil else { return }
        open = true
        stores.openPage = nil
    }

    private func load() async {
        if let cached = PageCache.shared.html(ref.id) {
            html = cached
            failure = nil
            return
        }
        do {
            let text = try await stores.api.page(ref.id)
            PageCache.shared.store(ref.id, text)
            html = text
            failure = nil
        } catch is CancellationError {
            // Scrolled away before it arrived.
        } catch {
            if Task.isCancelled { return }
            let status = (error as? APIError)?.httpStatus
            failure = status == 404 ? "Page not found" : "Could not load the page\(status.map { " (\($0))" } ?? "")"
        }
    }
}

/// The page full size, at desktop, tablet or phone width.
struct PageSheet: View {
    var title: String
    var html: String
    @Environment(\.dismiss) private var dismiss
    @State private var width: Width = .desktop

    enum Width: String, CaseIterable, Identifiable {
        case desktop = "Desktop", tablet = "Tablet", phone = "Phone"
        var id: String { rawValue }
        var symbol: String {
            switch self {
            case .desktop: "desktopcomputer"
            case .tablet: "ipad"
            case .phone: "iphone"
            }
        }
        var points: CGFloat? {
            switch self {
            case .desktop: nil
            case .tablet: 820
            case .phone: 390
            }
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "macwindow").font(.system(size: 12)).foregroundStyle(SF.muted)
                Text(title).font(SF.font(13, .medium)).lineLimit(1)
                Spacer(minLength: 12)
                Picker("Width", selection: $width) {
                    ForEach(Width.allCases) { w in
                        Label(w.rawValue, systemImage: w.symbol).tag(w)
                    }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .fixedSize()
                Button("Close") { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            Rectangle().fill(SF.border).frame(height: 1)
            Group {
                if let points = width.points {
                    PageWebView(html: html)
                        .frame(width: points)
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(SF.border))
                        .shadow(color: .black.opacity(0.12), radius: 12, y: 4)
                        .padding(16)
                } else {
                    PageWebView(html: html)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(SF.fill)
        }
        .frame(minWidth: 900, idealWidth: 1200, minHeight: 640, idealHeight: 820)
    }
}

/// A page in a web view that keeps no website data and goes nowhere: only the page itself and
/// links within it load. Its content can't make requests (see `PageHTML.csp`).
/// `onHeight` hears how tall the page is once it has loaded.
struct PageWebView: NSViewRepresentable {
    var html: String
    var onHeight: ((CGFloat) -> Void)?

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        let view = WKWebView(frame: .zero, configuration: config)
        view.navigationDelegate = context.coordinator
        view.uiDelegate = context.coordinator
        context.coordinator.onHeight = onHeight
        context.coordinator.load(html, in: view)
        return view
    }

    func updateNSView(_ view: WKWebView, context: Context) {
        context.coordinator.onHeight = onHeight
        if context.coordinator.loaded != html { context.coordinator.load(html, in: view) }
    }

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate {
        var loaded: String?
        var onHeight: ((CGFloat) -> Void)?

        func load(_ html: String, in view: WKWebView) {
            loaded = html
            view.loadHTMLString(PageHTML.framed(html), baseURL: nil)
        }

        /// The page itself (`about:blank`) and its own anchors; anything else is refused.
        func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
            decisionHandler(navigationAction.request.url?.scheme == "about" ? .allow : .cancel)
        }

        /// `window.open` and `target="_blank"` open nothing.
        func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
            nil
        }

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
