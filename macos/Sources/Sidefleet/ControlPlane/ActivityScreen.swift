import SidefleetKit
import SwiftUI

/// Everything instrumented agents did, newest first, with what the policies decided.
struct ActivityScreen: View {
    @Environment(Stores.self) private var stores
    @State private var outcome = "all"
    @State private var agent = ""
    @State private var owner = ""
    @State private var type = ""
    @State private var range = "today"

    private var control: ControlStore { stores.control }

    var body: some View {
        CPPage(title: "Activity", detail: "Tasks, tool calls, permission requests and decisions from every instrumented agent. Secrets never appear here.") {
            CPChip(label: Labelled("Live", .run))
        } content: {
            filters
            HStack(spacing: 6) {
                Text("Policy outcome").font(SF.font(12)).foregroundStyle(SF.muted).padding(.trailing, 4)
                CPPills(items: pills, selection: $outcome)
                Spacer()
            }
            table
        }
        .task(id: "\(stores.fleet.org?.id ?? "")|\(outcome)|\(agent)|\(owner)|\(type)|\(range)") {
            control.activityFilter = filter
            while !Task.isCancelled {
                await control.loadActivity()
                try? await Task.sleep(for: .seconds(10))
            }
        }
        .task(id: stores.fleet.org?.id) { if control.agents == nil { await control.loadAgents() } }
    }

    private var filter: ActivityFilter {
        let days: Double = range == "30d" ? 30 : range == "7d" ? 7 : 0
        let since = days == 0 ? Calendar.current.startOfDay(for: Date()) : Date().addingTimeInterval(-days * 86_400)
        return ActivityFilter(agent: agent.isEmpty ? nil : agent, owner: owner.isEmpty ? nil : owner, type: type.isEmpty ? nil : type,
                              outcome: outcome == "all" ? nil : outcome, since: since)
    }

    private var filters: some View {
        HStack(spacing: 12) {
            labelled("Agent") {
                Picker("Agent", selection: $agent) {
                    Text("All agents").tag("")
                    ForEach(control.agents ?? []) { a in Text(a.name).tag(a.id) }
                }
            }
            labelled("Owner") {
                Picker("Owner", selection: $owner) {
                    Text("Anyone").tag("")
                    ForEach(control.activityOwners, id: \.id) { o in Text(o.name).tag(o.id) }
                    Text("Unassigned").tag("unassigned")
                }
            }
            labelled("Event type") {
                Picker("Event type", selection: $type) {
                    Text("All events").tag("")
                    ForEach(ControlLabels.activityTypes, id: \.self) { t in Text(ControlLabels.eventType(t)).tag(t) }
                }
            }
            labelled("Date range") {
                Picker("Date range", selection: $range) {
                    Text("Today").tag("today")
                    Text("Last 7 days").tag("7d")
                    Text("Last 30 days").tag("30d")
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 14)
        .card(cornerRadius: 12)
    }

    private func labelled<V: View>(_ label: String, @ViewBuilder _ content: () -> V) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(SF.font(11.5)).foregroundStyle(SF.muted)
            content().labelsHidden().frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var pills: [CPPills.Item] {
        let counts = control.activity?.counts ?? [:]
        let total = counts.values.reduce(0, +)
        return ControlLabels.activityOutcomes.compactMap { o -> CPPills.Item? in
            guard let key = o.key else { return CPPills.Item(id: "all", label: o.label, count: total) }
            // Decided held calls and the watch outcomes only once there are any.
            if ControlLabels.activityOptionalOutcomes.contains(key) && (counts[key] ?? 0) == 0 && outcome != key { return nil }
            return CPPills.Item(id: key, label: o.label, count: counts[key] ?? 0)
        }
    }

    @ViewBuilder private var table: some View {
        if let page = control.activity {
            if page.events.isEmpty {
                CPEmpty(symbol: "waveform.path.ecg", title: outcome == "all" && agent.isEmpty && owner.isEmpty && type.isEmpty ? "Nothing here yet" : "Nothing matches these filters",
                        detail: "Every command your agents run shows up here with what the policies decided. Run a task to see it.")
            } else {
                ActivityRows(events: page.events).card(cornerRadius: 12)
            }
        } else {
            ProgressView().frame(maxWidth: .infinity).padding(40)
        }
    }
}
