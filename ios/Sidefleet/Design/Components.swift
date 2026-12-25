import SidefleetKit
import SwiftUI

// MARK: Status

enum DotStatus: Equatable {
    case run(RunStatus), online, offline, waiting

    var color: Color {
        switch self {
        case .run(let s):
            switch s {
            case .running: SF.run
            case .queued: SF.queue
            case .succeeded: SF.ok
            case .failed, .stopped: SF.err
            case .other: SF.off
            }
        case .online: SF.ok
        case .offline: SF.off
        case .waiting: SF.queue
        }
    }

    var breathes: Bool {
        switch self {
        case .run(.running), .waiting: true
        default: false
        }
    }

    var label: String {
        switch self {
        case .run(let s): s.label
        case .online: "Online"
        case .offline: "Offline"
        case .waiting: "Waiting on you"
        }
    }
}

/// The running dot breathes: the one ambient motion in the app, and it means "live".
struct StatusDot: View {
    var status: DotStatus
    var size: CGFloat = 8
    var dimmed = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Circle()
            .fill(status.color)
            .frame(width: size, height: size)
            .opacity(dimmed ? 0.4 : 1)
            .background {
                // Its own view: the state restarts when the status does, so a reused row never keeps a stale pulse.
                if status.breathes, !reduceMotion { Pulse(color: status.color, size: size).id(status.label) }
            }
            .accessibilityLabel(status.label)
    }

    private struct Pulse: View {
        var color: Color
        var size: CGFloat
        @State private var out = false

        var body: some View {
            Circle()
                .fill(color.opacity(out ? 0 : 0.5))
                .frame(width: size, height: size)
                .scaleEffect(out ? 2.4 : 1)
                .animation(.easeOut(duration: 1.8).repeatForever(autoreverses: false), value: out)
                .onAppear { out = true }
        }
    }
}

struct StatusPill: View {
    var status: RunStatus
    var label: String?
    var extra = ""

    private var tint: (Color, Color) {
        switch status {
        case .running: (SF.runSoft, SF.runInk)
        case .queued: (SF.queueSoft, SF.queueInk)
        case .succeeded: (SF.okSoft, SF.okInk)
        case .failed, .stopped: (SF.errSoft, SF.errInk)
        case .other: (SF.fill, SF.muted)
        }
    }

    var body: some View {
        HStack(spacing: 6) {
            StatusDot(status: .run(status), size: 6)
            Text(label ?? status.label)
            if !extra.isEmpty { Text(extra).monospacedDigit().opacity(0.75) }
        }
        .font(.footnote.weight(.medium))
        .foregroundStyle(tint.1)
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(tint.0, in: Capsule())
        .lineLimit(1)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(label ?? status.label) \(extra)")
    }
}

/// `+11 −7`.
struct DiffStatView: View {
    var add: Int
    var del: Int
    var style: Font.TextStyle = .footnote

    var body: some View {
        HStack(spacing: 5) {
            Text("+\(add.formatted())").foregroundStyle(SF.diffAddInk)
            Text("−\(del.formatted())").foregroundStyle(SF.diffDelInk)
        }
        .font(.mono(style))
        .monospacedDigit()
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(add) additions, \(del) deletions")
    }
}

/// Added, removed, renamed or changed.
struct FileStatusIcon: View {
    var status: String

    var body: some View {
        let (symbol, color): (String, Color) = switch status {
        case "added": ("plus.square", SF.diffAddInk)
        case "deleted": ("minus.square", SF.diffDelInk)
        case "renamed": ("arrow.right.square", SF.merged)
        default: ("smallcircle.filled.circle", SF.queue)
        }
        Image(systemName: symbol).font(.footnote).foregroundStyle(color).accessibilityLabel(status)
    }
}

/// A repo with its icon: `🚀 storefront`.
struct RepoTag: View {
    var repo: String
    var full = false
    @Environment(Stores.self) private var stores

    var body: some View {
        HStack(spacing: 5) {
            ProjectIconView(repo: repo, icon: stores.fleet.projects.icon(repo), size: 14)
            Text(full ? Format.repoLabel(repo) : ProjectIcon.name(repo)).lineLimit(1)
        }
        .accessibilityElement(children: .combine)
    }
}

extension String {
    /// A title for a row or a bar: Markdown's code marks would show as they are.
    var asTitle: String { replacingOccurrences(of: "`", with: "") }
}

// MARK: Surfaces

extension View {
    /// A hairline card on the app's white surface.
    func card(cornerRadius: CGFloat = 16) -> some View {
        background(SF.card, in: RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous).strokeBorder(SF.border, lineWidth: 1))
    }

    /// Something floating over content: glass where the system has it, material where it doesn't.
    @ViewBuilder func floating<S: InsettableShape>(in shape: S, interactive: Bool = false) -> some View {
        if #available(iOS 26, *) {
            glassEffect(interactive ? .regular.interactive() : .regular, in: shape)
        } else {
            background(.regularMaterial, in: shape)
                .overlay(shape.strokeBorder(SF.border, lineWidth: 1))
                .shadow(color: .black.opacity(0.08), radius: 12, y: 4)
        }
    }

    /// The app's ground behind a list or scroll view.
    func ground() -> some View {
        scrollContentBackground(.hidden).background(SF.background.ignoresSafeArea())
    }
}

// MARK: Buttons

/// The app's main action: ink on the warm ground.
struct PrimaryButtonStyle: ButtonStyle {
    var tint: Color = SF.ink
    var foreground: Color = SF.inkInverse
    var wide = false
    var compact = false

    func makeBody(configuration: Configuration) -> some View {
        Face(configuration: configuration, style: self)
    }

    private struct Face: View {
        var configuration: Configuration
        var style: PrimaryButtonStyle
        @Environment(\.isEnabled) private var isEnabled

        var body: some View {
            configuration.label
                .font((style.compact ? Font.footnote : .subheadline).weight(.semibold))
                .foregroundStyle(style.foreground)
                .padding(.horizontal, style.compact ? 14 : 18)
                .frame(maxWidth: style.wide ? .infinity : nil, minHeight: style.compact ? 34 : 46)
                .background(style.tint, in: Capsule())
                .contentShape(Capsule())
                .opacity(isEnabled ? 1 : 0.35)
                .scaleEffect(configuration.isPressed ? 0.97 : 1)
                .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
        }
    }
}

struct SecondaryButtonStyle: ButtonStyle {
    var tint: Color = SF.ink
    var wide = false
    var compact = false

    func makeBody(configuration: Configuration) -> some View {
        Face(configuration: configuration, style: self)
    }

    private struct Face: View {
        var configuration: Configuration
        var style: SecondaryButtonStyle
        @Environment(\.isEnabled) private var isEnabled

        var body: some View {
            configuration.label
                .font((style.compact ? Font.footnote : .subheadline).weight(.medium))
                .foregroundStyle(style.tint)
                .padding(.horizontal, style.compact ? 14 : 18)
                .frame(maxWidth: style.wide ? .infinity : nil, minHeight: style.compact ? 34 : 46)
                .background(configuration.isPressed ? SF.pressed : SF.fill, in: Capsule())
                .contentShape(Capsule())
                .opacity(isEnabled ? 1 : 0.4)
                .scaleEffect(configuration.isPressed ? 0.97 : 1)
                .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
        }
    }
}

/// A row that dims under the finger, without the system's tint.
struct RowButtonStyle: ButtonStyle {
    var cornerRadius: CGFloat = 0

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .contentShape(Rectangle())
            .background(configuration.isPressed ? SF.pressed.opacity(0.7) : .clear, in: RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
    }
}

/// A round send or stop button. The face is smaller than what it takes to hit it.
struct RoundIconButtonStyle: ButtonStyle {
    var background: Color = SF.ink
    var foreground: Color = SF.inkInverse
    var size: CGFloat = 34

    func makeBody(configuration: Configuration) -> some View {
        Face(configuration: configuration, style: self)
    }

    private struct Face: View {
        var configuration: Configuration
        var style: RoundIconButtonStyle
        @Environment(\.isEnabled) private var isEnabled

        var body: some View {
            configuration.label
                .font(.system(size: style.size * 0.46, weight: .bold))
                .foregroundStyle(style.foreground)
                .frame(width: style.size, height: style.size)
                .background(style.background, in: Circle())
                .opacity(isEnabled ? 1 : 0.25)
                .scaleEffect(configuration.isPressed ? 0.9 : 1)
                .frame(width: SF.touch, height: SF.touch)
                .contentShape(Rectangle())
                .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
                .animation(.easeOut(duration: 0.15), value: isEnabled)
        }
    }
}

/// Copies, and says so.
struct CopyButton: View {
    var text: () -> String
    var label: String?
    @State private var copied = false

    var body: some View {
        Button {
            Clipboard.copy(text())
            copied = true
            Task {
                try? await Task.sleep(for: .seconds(1.4))
                copied = false
            }
        } label: {
            HStack(spacing: 5) {
                Image(systemName: copied ? "checkmark" : "doc.on.doc")
                    .foregroundStyle(copied ? SF.okInk : SF.muted)
                    .contentTransition(.symbolEffect(.replace))
                if let label { Text(copied ? "Copied" : label) }
            }
            .font(.footnote.weight(.medium))
            .foregroundStyle(SF.muted)
            .frame(minWidth: 36, minHeight: 36)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(copied ? "Copied" : (label ?? "Copy"))
    }
}

/// A command or message to copy in full. It wraps, so the whole thing is visible. `copy` may hold a secret `shown` masks.
struct CommandBlock: View {
    var shown: String
    var copy: String?
    var label = "Copy"

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(shown)
                .font(.mono(.footnote))
                .foregroundStyle(SF.ink.opacity(0.9))
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, 12)
            HStack {
                Spacer()
                CopyButton(text: { copy ?? shown }, label: label)
            }
        }
        .padding(.horizontal, 14)
        .background(SF.code, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SF.border))
    }
}

// MARK: Motion

/// The line that says the agent is working: a light moving over the words.
struct Shimmer: View {
    var text: String
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if reduceMotion {
            Text(text).foregroundStyle(SF.muted)
        } else {
            TimelineView(.animation(minimumInterval: 1.0 / 30)) { timeline in
                let t = timeline.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 2) / 2
                let at = -0.3 + t * 1.6
                Text(text).foregroundStyle(
                    LinearGradient(stops: [.init(color: SF.muted, location: at - 0.25), .init(color: SF.ink, location: at), .init(color: SF.muted, location: at + 0.25)],
                                   startPoint: .leading, endPoint: .trailing)
                )
            }
        }
    }
}

/// Moving stripes in the running colour: a busy task slot.
struct BusyStripes: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 30, paused: reduceMotion)) { timeline in
            Canvas { ctx, size in
                ctx.fill(Path(CGRect(origin: .zero, size: size)), with: .color(SF.run.opacity(0.55)))
                let t = timeline.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 0.9) / 0.9
                let band: CGFloat = 6, period = band * 2
                var x = -size.height - period + CGFloat(reduceMotion ? 0 : t) * period
                while x < size.width {
                    var p = Path()
                    p.move(to: CGPoint(x: x, y: size.height))
                    p.addLine(to: CGPoint(x: x + size.height, y: 0))
                    p.addLine(to: CGPoint(x: x + size.height + band, y: 0))
                    p.addLine(to: CGPoint(x: x + band, y: size.height))
                    p.closeSubpath()
                    ctx.fill(p, with: .color(SF.run))
                    x += period
                }
            }
        }
    }
}

struct SkeletonBar: View {
    var width: CGFloat?
    var height: CGFloat = 14
    @State private var on = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        RoundedRectangle(cornerRadius: 5)
            .fill(SF.fill)
            .frame(width: width, height: height)
            .opacity(on ? 0.45 : 1)
            .animation(reduceMotion ? nil : .easeInOut(duration: 1).repeatForever(), value: on)
            .onAppear { on = true }
            .accessibilityHidden(true)
    }
}

/// Times that keep up with the clock, without redrawing whatever they sit in.
struct LiveText<Content: View>: View {
    var every: TimeInterval = 1
    @ViewBuilder var content: (Date) -> Content

    var body: some View {
        TimelineView(.periodic(from: .now, by: every)) { timeline in content(timeline.date) }
    }
}

// MARK: Layout

/// Wraps its children onto more lines, each line's items centred on each other.
struct FlowRow: Layout {
    var spacing: CGFloat = 8
    var lineSpacing: CGFloat = 8

    private func rows(_ width: CGFloat, _ subviews: Subviews) -> [[(LayoutSubview, CGSize)]] {
        var rows: [[(LayoutSubview, CGSize)]] = [[]]
        var x: CGFloat = 0
        for view in subviews {
            // Nothing is wider than the line it's on: long names truncate instead.
            var size = view.sizeThatFits(.unspecified)
            if size.width > width { size = view.sizeThatFits(ProposedViewSize(width: width, height: nil)) }
            if x > 0, x + size.width > width {
                rows.append([])
                x = 0
            }
            rows[rows.count - 1].append((view, size))
            x += size.width + spacing
        }
        return rows
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? .infinity
        let rows = rows(width, subviews).filter { !$0.isEmpty }
        let height = rows.reduce(0) { $0 + ($1.map(\.1.height).max() ?? 0) } + lineSpacing * CGFloat(max(0, rows.count - 1))
        let widest = rows.map { $0.reduce(0) { $0 + $1.1.width } + spacing * CGFloat($0.count - 1) }.max() ?? 0
        return CGSize(width: width == .infinity ? widest : min(width, widest), height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for row in rows(bounds.width, subviews) where !row.isEmpty {
            var x = bounds.minX
            let line = row.map(\.1.height).max() ?? 0
            for (view, size) in row {
                view.place(at: CGPoint(x: x, y: y + (line - size.height) / 2), proposal: ProposedViewSize(size))
                x += size.width + spacing
            }
            y += line + lineSpacing
        }
    }
}

// MARK: Toasts

/// Small messages near the bottom, some with an Undo. They sit above whatever the screen has there.
struct ToastOverlay: View {
    var center: ToastCenter

    var body: some View {
        VStack(spacing: 8) {
            ForEach(center.toasts) { toast in
                ToastRow(toast: toast) { center.dismiss(toast.id) }
                    .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
        .padding(.horizontal, SF.margin)
        .padding(.top, 4)
        .frame(maxWidth: 520)
        .animation(.spring(duration: 0.35, bounce: 0.15), value: center.toasts.map(\.id))
        .onChange(of: center.toasts.last?.id) { _, id in
            guard id != nil, let toast = center.toasts.last else { return }
            if toast.isError { Haptics.error() }
            AccessibilityNotification.Announcement([toast.title, toast.detail].compactMap { $0 }.joined(separator: ". ")).post()
        }
    }

    private struct ToastRow: View {
        var toast: Toast
        var dismiss: () -> Void
        @State private var drag: CGFloat = 0

        var body: some View {
            HStack(alignment: .center, spacing: 12) {
                Image(systemName: toast.isError ? "exclamationmark.circle.fill" : "checkmark.circle.fill")
                    .foregroundStyle(toast.isError ? SF.err : SF.ok)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 1) {
                    Text(toast.title).font(.subheadline.weight(.semibold)).foregroundStyle(SF.ink)
                    if let detail = toast.detail {
                        Text(detail).font(.footnote).foregroundStyle(SF.muted).lineLimit(3)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if let title = toast.actionTitle, let action = toast.action {
                    Button(title) {
                        action()
                        dismiss()
                    }
                    .buttonStyle(SecondaryButtonStyle(compact: true))
                }
            }
            .padding(.leading, 14)
            .padding(.trailing, 12)
            .padding(.vertical, 11)
            .floating(in: RoundedRectangle(cornerRadius: 20, style: .continuous))
            .offset(y: min(0, drag))
            .gesture(
                DragGesture(minimumDistance: 8)
                    .onChanged { drag = $0.translation.height }
                    .onEnded { v in
                        if v.translation.height < -20 { dismiss() }
                        withAnimation(.spring(duration: 0.25)) { drag = 0 }
                    }
            )
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("toast")
        }
    }
}
