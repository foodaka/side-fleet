import SidefleetKit
import SwiftUI

extension Path {
    /// A parsed SVG path scaled from its artboard into `size`.
    init(commands: [PathCommand], artboard: CGFloat, size: CGSize) {
        self.init()
        let sx = size.width / artboard, sy = size.height / artboard
        for c in commands {
            switch c {
            case .move(let x, let y):
                move(to: CGPoint(x: x * sx, y: y * sy))
            case .line(let x, let y):
                addLine(to: CGPoint(x: x * sx, y: y * sy))
            case .curve(let x, let y, let c1x, let c1y, let c2x, let c2y):
                addCurve(to: CGPoint(x: x * sx, y: y * sy), control1: CGPoint(x: c1x * sx, y: c1y * sy), control2: CGPoint(x: c2x * sx, y: c2y * sy))
            case .close:
                closeSubpath()
            }
        }
    }
}

private let strandCommands = BrandPaths.strands.map { (commands: SVGPath.parse($0.path), hue: Color(rgb: $0.hue)) }
private let agentCommands: [AgentID: [PathCommand]] = [
    .claude: SVGPath.parse(BrandPaths.claude),
    .codex: SVGPath.parse(BrandPaths.codex),
    .opencode: SVGPath.parse(BrandPaths.opencode),
    .antigravity: SVGPath.parse(BrandPaths.antigravity),
]

/// The page on the left, fibres fanning out to two machines: a fleet.
struct LogoMark: View {
    var size: CGFloat = 20
    /// Pulses run to each machine in turn. Only while connecting: motion means something is happening.
    var animated = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if animated, !reduceMotion {
            TimelineView(.animation) { timeline in
                canvas(time: timeline.date.timeIntervalSinceReferenceDate)
            }
        } else {
            canvas(time: nil)
        }
    }

    private func canvas(time: TimeInterval?) -> some View {
        Canvas { ctx, canvasSize in
            let width = 1.6 * canvasSize.width / 32
            for (i, strand) in strandCommands.enumerated() {
                let path = Path(commands: strand.commands, artboard: 32, size: canvasSize)
                ctx.stroke(path, with: .color(strand.hue.opacity(time == nil ? 0.9 : 0.42)), style: StrokeStyle(lineWidth: width, lineCap: .round, lineJoin: .round))
                if let time {
                    // Same loop as site/brand/mark-animated.svg: to the top machine, then the bottom one.
                    let phase = (time + (i < 3 ? 0 : 1.6)).truncatingRemainder(dividingBy: 3.2) / 1.6
                    if phase < 1 {
                        let eased = phase * phase * (3 - 2 * phase)
                        let head = path.trimmedPath(from: max(0, eased - 0.22), to: min(1, eased))
                        ctx.stroke(head, with: .color(strand.hue), style: StrokeStyle(lineWidth: width * 1.25, lineCap: .round))
                    }
                }
            }
            let r = BrandPaths.dotRadius * canvasSize.width / 32
            for dot in BrandPaths.dots {
                let c = CGPoint(x: dot.x * canvasSize.width / 32, y: dot.y * canvasSize.height / 32)
                ctx.fill(Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2)), with: .color(SF.ink))
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

/// Claude's mark keeps its orange; the others follow the text.
struct AgentIcon: View {
    var agent: AgentID
    @ScaledMetric private var size: CGFloat

    init(agent: AgentID, size: CGFloat = 14, relativeTo style: Font.TextStyle = .footnote) {
        self.agent = agent
        _size = ScaledMetric(wrappedValue: size, relativeTo: style)
    }

    var body: some View {
        Group {
            if agent == .claude {
                shape.fill(Color(rgb: 0xD97757), style: FillStyle(eoFill: true))
            } else {
                shape.fill(.foreground, style: FillStyle(eoFill: true))
            }
        }
        .frame(width: size, height: size)
        .accessibilityLabel(Format.agentName(agent))
    }

    private var shape: AgentShape { AgentShape(commands: agentCommands[agent] ?? [], artboard: agent == .antigravity ? 16 : 24) }
}

private struct AgentShape: Shape {
    var commands: [PathCommand]
    var artboard: CGFloat = 24
    func path(in rect: CGRect) -> Path { Path(commands: commands, artboard: artboard, size: rect.size) }
}

extension PullRequest {
    var symbol: String { PRStyle.symbol(state, draft: draft) }
    var ink: Color { PRStyle.ink(state, draft: draft) }
    var soft: Color { PRStyle.soft(state, draft: draft) }
}

/// A pull request's state as GitHub colours it: open, draft, merged or closed.
enum PRStyle {
    static func symbol(_ state: String, draft: Bool) -> String {
        state == "merged" ? "arrow.triangle.merge" : state == "closed" ? "xmark.circle" : draft ? "circle.dashed" : "arrow.triangle.pull"
    }

    static func ink(_ state: String, draft: Bool) -> Color {
        state == "merged" ? SF.merged : state == "closed" ? SF.errInk : draft ? SF.muted : SF.okInk
    }

    static func soft(_ state: String, draft: Bool) -> Color {
        state == "merged" ? SF.mergedSoft : state == "closed" ? SF.errSoft : draft ? SF.fill : SF.okSoft
    }
}

/// A repo's icon: an emoji, a letter on a colour, or a small picture.
struct ProjectIconView: View {
    var repo: String
    var icon: ProjectIcon
    @ScaledMetric private var size: CGFloat

    init(repo: String, icon: ProjectIcon, size: CGFloat = 16, relativeTo style: Font.TextStyle = .footnote) {
        self.repo = repo
        self.icon = icon
        _size = ScaledMetric(wrappedValue: size, relativeTo: style)
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: max(3, (size * 0.26).rounded()), style: .continuous)
        ZStack {
            switch icon.kind {
            case .image:
                if let image = ProjectImages.image(icon) {
                    Image(uiImage: image).resizable().interpolation(.high).aspectRatio(contentMode: .fill)
                } else {
                    shape.fill(SF.fill)
                }
            case .emoji:
                shape.fill(SF.fill)
                Text(icon.value).font(.system(size: (size * 0.68).rounded()))
            case .letter:
                shape.fill(Color(rgb: icon.rgb ?? 0x6b6a65))
                Text(ProjectIcon.letter(repo))
                    .font(.system(size: (size * 0.6).rounded(), weight: .semibold))
                    .foregroundStyle(.white)
            }
        }
        .frame(width: size, height: size)
        .clipShape(shape)
        .accessibilityHidden(true)
    }
}

/// Decoded image icons, so a list of rows doesn't decode base64 on every draw. NSCache is thread-safe.
private enum ProjectImages {
    private static let cache = NSCache<NSString, UIImage>()

    static func image(_ icon: ProjectIcon) -> UIImage? {
        let key = icon.value as NSString
        if let hit = cache.object(forKey: key) { return hit }
        guard let data = icon.imageData, let image = UIImage(data: data) else { return nil }
        cache.setObject(image, forKey: key)
        return image
    }
}

/// A teammate's GitHub picture, with their initial while it loads or if it can't.
struct Avatar: View {
    var login: String?
    @ScaledMetric private var size: CGFloat
    @Environment(Stores.self) private var stores: Stores?
    @State private var image: UIImage?

    init(login: String?, size: CGFloat = 20) {
        self.login = login
        _size = ScaledMetric(wrappedValue: size, relativeTo: .footnote)
    }

    /// The demo's logins are made up and must not be looked up.
    private var loads: Bool { stores.map { !$0.isDemo } ?? false }

    var body: some View {
        ZStack {
            Circle().fill(SF.ink.opacity(0.1))
            Text((login ?? "?").prefix(1).uppercased())
                .font(.system(size: max(9, (size * 0.45).rounded()), weight: .semibold))
                .foregroundStyle(SF.ink.opacity(0.7))
            if let image {
                Image(uiImage: image).resizable().interpolation(.high).aspectRatio(contentMode: .fill).transition(.opacity)
            }
        }
        .frame(width: size, height: size)
        .clipShape(Circle())
        .accessibilityLabel(login.map { "@\($0)" } ?? "Teammate")
        .task(id: login) {
            image = nil
            guard loads, let login, !login.isEmpty else { return }
            let loaded = await AvatarCache.shared.image(for: login)
            withAnimation(.easeOut(duration: 0.15)) { image = loaded }
        }
    }
}

/// GitHub pictures by login, fetched once and kept while the app runs.
@MainActor
private final class AvatarCache {
    static let shared = AvatarCache()

    private var images: [String: UIImage] = [:]
    private var missing: Set<String> = []
    private var loading: [String: Task<UIImage?, Never>] = [:]
    private let session: URLSession = {
        // No cookies and nothing on disk: this is a public picture, and GitHub needn't learn more than the login.
        let config = URLSessionConfiguration.ephemeral
        config.httpShouldSetCookies = false
        config.httpCookieAcceptPolicy = .never
        config.timeoutIntervalForRequest = 15
        return URLSession(configuration: config)
    }()

    func image(for login: String) async -> UIImage? {
        let key = login.lowercased()
        if let image = images[key] { return image }
        if missing.contains(key) { return nil }
        if let task = loading[key] { return await task.value }
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-"))
        guard let name = login.addingPercentEncoding(withAllowedCharacters: allowed), let url = URL(string: "https://github.com/\(name).png?size=128") else { return nil }
        let session = session
        let task = Task<UIImage?, Never> {
            guard let (data, response) = try? await session.data(from: url), (response as? HTTPURLResponse)?.statusCode == 200 else { return nil }
            return UIImage(data: data)
        }
        loading[key] = task
        let image = await task.value
        loading[key] = nil
        if let image { images[key] = image } else { missing.insert(key) }
        return image
    }
}
