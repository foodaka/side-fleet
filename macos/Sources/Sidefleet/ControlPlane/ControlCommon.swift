import AppKit
import SidefleetKit
import SwiftUI

/// The control plane's pages, as web/src/routes/control/ has them.
enum ControlPage: Hashable {
    case dashboard, agents, activity, approvals, policies, audit
    case agent(String)

    var title: String {
        switch self {
        case .dashboard: "Dashboard"
        case .agents, .agent: "Agents"
        case .activity: "Activity"
        case .approvals: "Approvals"
        case .policies: "Policies"
        case .audit: "Audit log"
        }
    }
}

/// Picks the page, or the explainer while the org hasn't turned the control plane on. The sidebar has
/// one link to them all, so each page has the others as tabs above it.
struct ControlScreen: View {
    var page: ControlPage
    @Environment(Stores.self) private var stores

    var body: some View {
        if stores.fleet.enforcement == .off && page == .dashboard {
            ControlOffScreen()
        } else {
            VStack(spacing: 0) {
                if stores.fleet.enforcement != .off { ControlTabs(page: page) }
                screen
            }
            .background(SF.background)
        }
    }

    @ViewBuilder private var screen: some View {
        switch page {
        case .dashboard: ControlDashboardScreen()
        case .agents: AgentsScreen()
        case .agent(let id): AgentScreen(agentID: id).id(id)
        case .activity: ActivityScreen()
        case .approvals: ApprovalsScreen()
        case .policies: PoliciesScreen()
        case .audit: AuditScreen()
        }
    }
}

/// The control plane's pages, as tabs.
private struct ControlTabs: View {
    var page: ControlPage
    @Environment(Stores.self) private var stores

    private static let tabs: [ControlPage] = [.dashboard, .agents, .activity, .approvals, .policies, .audit]

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 4) {
                ForEach(Self.tabs, id: \.self) { tab in
                    // An agent's own page is under Agents.
                    let on = tab.title == page.title
                    Button {
                        stores.route = .control(tab)
                    } label: {
                        HStack(spacing: 6) {
                            Text(tab.title).font(SF.font(13, on ? .medium : .regular))
                            badge(tab)
                        }
                        .foregroundStyle(on ? SF.ink : SF.muted)
                        .lineLimit(1)
                        .padding(.horizontal, 12)
                        .frame(height: 38)
                        .overlay(alignment: .bottom) { Rectangle().fill(on ? SF.ink : .clear).frame(height: 2) }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(on ? [.isSelected] : [])
                }
                Spacer(minLength: 0)
            }
            Rectangle().fill(SF.border).frame(height: 1)
        }
        .column(SF.wideColumn)
        .padding(.horizontal, 28)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Control plane")
    }

    @ViewBuilder private func badge(_ tab: ControlPage) -> some View {
        if tab == .agents, let n = stores.control.agents?.count {
            Text("\(n)").font(SF.font(11.5)).monospacedDigit().foregroundStyle(SF.muted)
        } else if tab == .approvals, let n = stores.fleet.control?.pendingApprovals, n > 0 {
            Text("\(n)")
                .font(SF.font(11, .semibold))
                .monospacedDigit()
                .foregroundStyle(SF.queueInk)
                .padding(.horizontal, 6)
                .frame(minWidth: 20, minHeight: 18)
                .background(SF.queueSoft, in: Capsule())
                .accessibilityLabel("\(n) waiting")
        }
    }
}

extension ControlTone {
    var colors: (soft: Color, ink: Color, dot: Color) {
        switch self {
        case .ok: (SF.okSoft, SF.okInk, SF.ok)
        case .warn: (SF.queueSoft, SF.queueInk, SF.queue)
        case .err: (SF.errSoft, SF.errInk, SF.err)
        case .run: (SF.runSoft, SF.runInk, SF.run)
        case .off: (SF.fill, SF.muted, SF.off)
        }
    }
}

/// A coloured pill: a status, a decision, an outcome.
struct CPChip: View {
    var label: Labelled
    var dot = true

    var body: some View {
        let c = label.tone.colors
        HStack(spacing: 6) {
            if dot { Circle().fill(c.dot).frame(width: 6, height: 6) }
            Text(label.label).font(SF.font(12, .medium)).lineLimit(1)
        }
        .foregroundStyle(c.ink)
        .padding(.horizontal, 9)
        .frame(height: 22)
        .background(c.soft, in: Capsule())
        .fixedSize()
    }
}

/// A page of the control plane: its header, then whatever it shows, scrolling.
struct CPPage<Trailing: View, Content: View>: View {
    var title: String
    var detail: String
    @ViewBuilder var trailing: () -> Trailing
    @ViewBuilder var content: () -> Content

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                ScreenHeader(title: title, detail: detail, trailing: trailing)
                content()
            }
            .column(SF.wideColumn)
            .padding(.horizontal, 28)
            .padding(.top, 24)
            .padding(.bottom, 40)
        }
        .background(SF.background)
    }
}

/// Pills that pick one of a few: status, outcome.
struct CPPills: View {
    struct Item: Identifiable {
        var id: String
        var label: String
        var count: Int?
    }

    var items: [Item]
    @Binding var selection: String

    var body: some View {
        HStack(spacing: 6) {
            ForEach(items) { item in
                let on = item.id == selection
                Button {
                    selection = item.id
                } label: {
                    HStack(spacing: 5) {
                        Text(item.label)
                        if let n = item.count { Text("\(n)").monospacedDigit().opacity(0.7) }
                    }
                    .font(SF.font(12.5))
                    .foregroundStyle(on ? SF.inkInverse : SF.muted)
                    .padding(.horizontal, 11)
                    .frame(height: 28)
                    .background(on ? SF.ink : SF.card, in: Capsule())
                    .overlay(Capsule().strokeBorder(on ? SF.ink : SF.border))
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(on ? [.isSelected] : [])
            }
        }
    }
}

/// Tabs with an underline, as on the agent page and Approvals.
struct CPTabs: View {
    var tabs: [(id: String, label: String)]
    @Binding var selection: String

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 4) {
                ForEach(tabs, id: \.id) { tab in
                    let on = tab.id == selection
                    Button {
                        selection = tab.id
                    } label: {
                        Text(tab.label)
                            .font(SF.font(13, on ? .medium : .regular))
                            .foregroundStyle(on ? SF.ink : SF.muted)
                            .padding(.horizontal, 12)
                            .frame(height: 34)
                            .overlay(alignment: .bottom) { Rectangle().fill(on ? SF.ink : .clear).frame(height: 2) }
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(on ? [.isSelected] : [])
                }
                Spacer()
            }
            Rectangle().fill(SF.border).frame(height: 1)
        }
    }
}

/// A card with a heading row.
struct CPSection<Trailing: View, Content: View>: View {
    var title: String
    @ViewBuilder var trailing: () -> Trailing
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(title).font(SF.font(14, .semibold))
                Spacer()
                trailing()
            }
            .padding(.horizontal, 20)
            .padding(.top, 16)
            .padding(.bottom, 10)
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(cornerRadius: 12)
    }
}

extension CPSection where Trailing == EmptyView {
    init(title: String, @ViewBuilder content: @escaping () -> Content) {
        self.init(title: title, trailing: { EmptyView() }, content: content)
    }
}

/// A label and its value, as the agent page's identity card lists them.
struct KVRow: View {
    var label: String
    var value: String
    var mono = false
    var warn = false

    var body: some View {
        VStack(spacing: 0) {
            Divider()
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(label).font(SF.font(13)).foregroundStyle(SF.muted).frame(width: 130, alignment: .leading)
                Text(value.isEmpty ? "–" : value)
                    .font(mono ? SF.mono(12.5) : SF.font(13))
                    .foregroundStyle(warn ? SF.queueInk : SF.ink)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.vertical, 8)
        }
    }
}

/// A coloured strip across a page: suspended, nobody owns it.
struct CPBanner<Trailing: View>: View {
    var tone: ControlTone
    var symbol: String
    var title: String
    var detail: String
    @ViewBuilder var trailing: () -> Trailing

    var body: some View {
        let c = tone.colors
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: symbol).font(.system(size: 14)).padding(.top, 1)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(SF.font(13, .semibold))
                Text(detail).font(SF.font(12)).fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 8)
            trailing()
        }
        .foregroundStyle(c.ink)
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .background(c.soft, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    }
}

/// When something happened: `14:32:08` today, else `27 Nov 14:32`.
enum CPTime {
    private static let today: DateFormatter = {
        let f = DateFormatter()
        f.dateFormat = "HH:mm:ss"
        return f
    }()

    private static let other: DateFormatter = {
        let f = DateFormatter()
        f.setLocalizedDateFormatFromTemplate("dMMM HH:mm")
        return f
    }()

    static func clock(_ date: Date?) -> String {
        guard let date else { return "" }
        return Calendar.current.isDateInToday(date) ? today.string(from: date) : other.string(from: date)
    }
}

/// The empty state a page shows, saying what will appear and how to see one.
struct CPEmpty: View {
    var symbol: String
    var title: String
    var detail: String

    var body: some View {
        VStack(spacing: 6) {
            Image(systemName: symbol).font(.system(size: 20)).foregroundStyle(SF.faint).padding(.bottom, 4)
            Text(title).font(SF.font(13.5, .semibold))
            Text(detail).font(SF.font(13)).foregroundStyle(SF.muted).multilineTextAlignment(.center).frame(maxWidth: 460)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 36)
        .padding(.horizontal, 20)
        .card(cornerRadius: 12)
    }
}

/// The activity table every page shares: time, agent, event, tool and action, outcome, policy.
struct ActivityRows: View {
    var events: [ActivityEvent]
    var showOwner = true
    @Environment(Stores.self) private var stores

    // The fixed columns leave room for the action at the narrowest window: the policy sits under
    // the outcome rather than in a column of its own.
    private enum W {
        static let time: CGFloat = 58, agent: CGFloat = 150, event: CGFloat = 108, action: CGFloat = 170, outcome: CGFloat = 156
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Text("Time").frame(width: W.time, alignment: .leading)
                Text(showOwner ? "Agent · owner" : "Agent").frame(width: W.agent, alignment: .leading)
                Text("Event").frame(width: W.event, alignment: .leading)
                Text("Tool · action").frame(minWidth: W.action, maxWidth: .infinity, alignment: .leading).layoutPriority(1)
                Text("Outcome · policy").frame(width: W.outcome, alignment: .leading)
            }
            .lineLimit(1)
            .font(SF.font(11.5, .medium))
            .foregroundStyle(SF.muted)
            .padding(.horizontal, 16)
            .padding(.vertical, 9)
            ForEach(events) { e in
                Divider()
                HStack(alignment: .top, spacing: 12) {
                    Text(CPTime.clock(e.at)).font(SF.mono(11.5)).foregroundStyle(SF.muted).frame(width: W.time, alignment: .leading)
                    VStack(alignment: .leading, spacing: 1) {
                        if let a = e.agent {
                            Button(a.name) { stores.route = .control(.agent(a.id)) }
                                .buttonStyle(LinkButtonStyle(color: SF.ink, hoverColor: SF.muted))
                                .font(SF.font(13, .medium))
                                .lineLimit(2)
                                .multilineTextAlignment(.leading)
                                .help(a.name)
                        }
                        if showOwner, !e.ownerLabel.isEmpty {
                            Text(e.ownerLabel).font(SF.font(11.5)).foregroundStyle(e.owner == nil ? SF.queueInk : SF.muted).lineLimit(1)
                        }
                    }
                    .frame(width: W.agent, alignment: .leading)
                    Text(e.typeLabel).font(SF.font(12.5)).foregroundStyle(SF.muted).frame(width: W.event, alignment: .leading)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(e.tool).font(SF.mono(11.5)).foregroundStyle(SF.muted).lineLimit(1)
                        Text(e.action).font(SF.mono(12)).lineLimit(2).truncationMode(.tail).help(e.action)
                    }
                    .frame(minWidth: W.action, maxWidth: .infinity, alignment: .leading)
                    .layoutPriority(1)
                    VStack(alignment: .leading, spacing: 3) {
                        CPChip(label: e.outcomeLabel)
                        Text(e.policy?.name ?? "No policy").font(SF.font(11.5)).foregroundStyle(SF.muted).lineLimit(1).help(e.policy?.name ?? "")
                    }
                    .frame(width: W.outcome, alignment: .leading)
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 9)
            }
        }
    }
}

/// Save data where someone picks, for the audit export.
@MainActor
enum SaveFile {
    /// Asks where, then writes. The file's URL, or nil when cancelled; throws when it can't be written.
    @discardableResult
    static func save(_ data: Data, suggested name: String) throws -> URL? {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = name
        panel.canCreateDirectories = true
        guard panel.runModal() == .OK, let url = panel.url else { return nil }
        try data.write(to: url)
        return url
    }
}

extension CPPage where Trailing == EmptyView {
    init(title: String, detail: String, @ViewBuilder content: @escaping () -> Content) {
        self.init(title: title, detail: detail, trailing: { EmptyView() }, content: content)
    }
}

extension CPBanner where Trailing == EmptyView {
    init(tone: ControlTone, symbol: String, title: String, detail: String) {
        self.init(tone: tone, symbol: symbol, title: title, detail: detail) { EmptyView() }
    }
}
