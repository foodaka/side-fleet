import Charts
import SidefleetKit
import SwiftUI

/// What your agents used: the total, when, and which models, repos and machines it went to.
struct UsageScreen: View {
    @Environment(Stores.self) private var stores
    @State private var selected: Date?

    private var store: UsageStore { stores.usage }
    private var tokens: Bool { store.metric == .tokens }

    var body: some View {
        @Bindable var store = stores.usage
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                Picker("Period", selection: $store.period) { ForEach(UsageStore.Period.allCases) { Text($0.label).tag($0) } }.pickerStyle(.segmented)
                if let data = store.data {
                    if data.totals.runs == 0 {
                        ContentUnavailableView("Nothing used yet", systemImage: "chart.bar", description: Text("Run a task, and what it used shows here.")).padding(.top, 40)
                    } else {
                        headline(data.totals)
                        chart(data)
                        breakdown(data)
                        if data.limits.contains(where: { ($0.limitedUntil ?? .distantPast) > stores.fleet.now }) { limits(data.limits) }
                    }
                } else if let error = store.error {
                    ContentUnavailableView {
                        Label("Couldn’t load it", systemImage: "wifi.exclamationmark")
                    } description: { Text(error) } actions: { Button("Try again") { Task { await store.load() } }.buttonStyle(PrimaryButtonStyle()) }
                } else {
                    SkeletonBar(width: 160, height: 40)
                    SkeletonBar(height: 200)
                    SkeletonBar(height: 160)
                }
            }
            .padding(SF.margin)
            .opacity(store.loading && store.data != nil ? 0.6 : 1)
            .animation(.easeOut(duration: 0.2), value: store.loading)
        }
        .background(SF.background.ignoresSafeArea())
        .navigationTitle("Usage")
        .navigationBarTitleDisplayMode(.inline)
        .task(id: store.period) {
            selected = nil
            await store.load()
        }
        .refreshable { await store.load() }
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Picker("Measure", selection: $store.metric) {
                        Label("Cost", systemImage: "dollarsign").tag(UsageStore.Metric.cost)
                        Label("Tokens", systemImage: "number").tag(UsageStore.Metric.tokens)
                    }
                } label: {
                    Image(systemName: tokens ? "number" : "dollarsign")
                }
                .accessibilityLabel("Measure: \(store.metric.rawValue)")
            }
        }
    }

    private func headline(_ t: UsageTotals) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(tokens ? UsageFormat.tokens(t.tokens) : UsageFormat.usd(t.costUsd)).font(.system(.largeTitle, weight: .semibold)).foregroundStyle(SF.ink).contentTransition(.numericText())
            Text("\(tokens ? "tokens" : "at API prices") over \(Format.plural(Int(t.runs), "message")) in \(Format.plural(Int(t.threads), "task"))").font(.subheadline).foregroundStyle(SF.muted)
            if !tokens, t.unpricedTokens > 0 { Text("Leaves out \(UsageFormat.tokens(t.unpricedTokens)) tokens of models with no known price.").font(.footnote).foregroundStyle(SF.queueInk) }
        }
        .accessibilityElement(children: .combine)
    }

    // MARK: The chart

    private struct Bar: Identifiable {
        var at: Date
        var agent: String
        var value: Double
        var id: String { "\(at.timeIntervalSince1970)-\(agent)" }
    }

    /// One order and one colour each, whatever is in the period: an agent never changes colour.
    private static let agents: [(id: String, color: Color)] = [
        ("claude", .adaptive(0xd97757, 0xd97757)), ("opencode", .adaptive(0x2f74c0, 0x4a8fd8)), ("codex", .adaptive(0xb98a00, 0xb58c1a)), ("antigravity", .adaptive(0x8b5cf6, 0x9a7bf0)),
    ]
    private static func color(_ id: String) -> Color { agents.first { $0.id == id }?.color ?? SF.muted }
    private static func name(_ id: String) -> String { AgentID(rawValue: id).map { Format.agentName($0) } ?? id }

    private func date(_ bucket: String) -> Date? {
        if bucket.count > 10 { return Timestamp.parse(bucket) }
        // A UTC day, shown as that same day here rather than shifted into the one before.
        let p = bucket.split(separator: "-").compactMap { Int($0) }
        return p.count == 3 ? Calendar.current.date(from: DateComponents(year: p[0], month: p[1], day: p[2])) : nil
    }

    private func value(_ b: AgentBucket?) -> Double { b.map { tokens ? Double($0.tokens) : $0.costUsd } ?? 0 }
    private func text(_ v: Double) -> String { tokens ? UsageFormat.tokens(Int64(v)) : UsageFormat.usd(v) }

    private func chart(_ data: UsageResponse) -> some View {
        let hourly = store.period == .day
        let unit: Calendar.Component = hourly ? .hour : .day
        let used = Self.agents.map(\.id).filter { id in data.agents.contains { $0.agent == id && (tokens ? $0.tokens > 0 : $0.costUsd > 0) } }
        let bars = data.series.flatMap { p in date(p.bucket).map { at in used.compactMap { a in p.byAgent[a].map { Bar(at: at, agent: a, value: value($0)) } } } ?? [] }
        let picked = selected.flatMap { s in data.series.first { date($0.bucket).map { Calendar.current.isDate($0, equalTo: s, toGranularity: unit) } ?? false } }
        return VStack(alignment: .leading, spacing: 12) {
            // The bar under your finger, or what the colours mean.
            if let picked, let at = date(picked.bucket) {
                HStack(spacing: 10) {
                    Text(hourly ? at.formatted(.dateTime.hour()) : at.formatted(.dateTime.weekday().month().day())).foregroundStyle(SF.muted)
                    Text(text(tokens ? Double(picked.tokens) : picked.costUsd)).fontWeight(.semibold)
                    Spacer(minLength: 0)
                    ForEach(used.filter { value(picked.byAgent[$0]) > 0 }, id: \.self) { a in key(a, text(value(picked.byAgent[a]))) }
                }
                .font(.footnote).lineLimit(1).minimumScaleFactor(0.7).monospacedDigit().frame(height: 20)
            } else if used.count > 1 {
                HStack(spacing: 14) { ForEach(used, id: \.self) { key($0, Self.name($0)) } }.font(.footnote).lineLimit(1).minimumScaleFactor(0.7).frame(height: 20)
            }
            Chart(bars) { b in
                BarMark(x: .value("When", b.at, unit: unit), y: .value(tokens ? "Tokens" : "Cost", b.value), width: .ratio(store.period == .quarter ? 0.8 : 0.66))
                    .foregroundStyle(Self.color(b.agent))
                    .cornerRadius(2)
                    .opacity(picked == nil || Calendar.current.isDate(b.at, equalTo: selected ?? b.at, toGranularity: unit) ? 1 : 0.35)
                    .accessibilityLabel("\(Self.name(b.agent)), \(b.at.formatted(date: .abbreviated, time: hourly ? .shortened : .omitted))")
                    .accessibilityValue(text(b.value))
            }
            .chartXSelection(value: $selected)
            .chartYAxis {
                AxisMarks(position: .trailing, values: .automatic(desiredCount: 4)) { v in
                    AxisGridLine().foregroundStyle(SF.border)
                    AxisValueLabel { if let d = v.as(Double.self) { Text(tokens ? UsageFormat.tokens(Int64(d)) : "$\(d.formatted(.number.precision(.fractionLength(0...2))))").foregroundStyle(SF.muted) } }
                }
            }
            .chartXAxis {
                AxisMarks(values: .automatic(desiredCount: 4)) { _ in
                    AxisValueLabel(format: hourly ? .dateTime.hour() : .dateTime.month(.abbreviated).day()).foregroundStyle(SF.muted)
                }
            }
            .frame(height: 200)
            .sensoryFeedback(.selection, trigger: picked?.bucket)
        }
        .padding(16)
        .card(cornerRadius: 20)
    }

    private func key(_ agent: String, _ label: String) -> some View {
        HStack(spacing: 5) {
            RoundedRectangle(cornerRadius: 2.5).fill(Self.color(agent)).frame(width: 9, height: 9)
            Text(label).foregroundStyle(SF.ink)
        }
        .accessibilityElement(children: .combine)
    }

    // MARK: Where it went

    private struct Row: Identifiable {
        var id: String
        var name: String
        var detail: String
        var value: Double
        var color: Color
        var unpriced = false
    }

    private func breakdown(_ data: UsageResponse) -> some View {
        @Bindable var store = stores.usage
        let rows: [Row] = switch store.breakdown {
        case .repo: store.sortedRepos.map { Row(id: $0.id, name: Format.repoLabel($0.repo), detail: Format.plural(Int($0.runs), "message"), value: tokens ? Double($0.tokens) : $0.costUsd, color: SF.ink.opacity(0.7)) }
        case .machine: store.sortedMachines.map { Row(id: $0.id, name: $0.displayName, detail: Format.plural(Int($0.runs), "message"), value: tokens ? Double($0.tokens) : $0.costUsd, color: SF.ink.opacity(0.7)) }
        default: store.sortedModels.map { Row(id: $0.id, name: Format.modelName($0.model, agent: AgentID(rawValue: $0.agent)), detail: "\(Self.name($0.agent)), \(Format.plural(Int($0.runs), "message"))", value: tokens ? Double($0.tokens) : $0.costUsd, color: Self.color($0.agent), unpriced: $0.unpriced) }
        }
        let peak = max(rows.map(\.value).max() ?? 0, 0.000001)
        return VStack(alignment: .leading, spacing: 16) {
            Picker("By", selection: $store.breakdown) { ForEach([UsageStore.Breakdown.model, .repo, .machine]) { Text($0.rawValue).tag($0) } }.pickerStyle(.segmented)
            ForEach(rows) { r in
                VStack(alignment: .leading, spacing: 6) {
                    HStack(alignment: .firstTextBaseline) {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(r.name).font(.subheadline).foregroundStyle(SF.ink).lineLimit(1).truncationMode(.middle)
                            Text(r.detail).font(.caption).foregroundStyle(SF.muted)
                        }
                        Spacer(minLength: 8)
                        Text(r.unpriced && !tokens ? "No price" : text(r.value)).font(.subheadline.weight(.medium)).monospacedDigit().foregroundStyle(r.unpriced && !tokens ? SF.muted : SF.ink)
                    }
                    GeometryReader { g in Capsule().fill(r.color).frame(width: max(3, g.size.width * r.value / peak)) }.frame(height: 5).accessibilityHidden(true)
                }
                .accessibilityElement(children: .combine)
            }
        }
        .padding(16)
        .card(cornerRadius: 20)
        .animation(.snappy, value: store.breakdown)
    }

    private func limits(_ list: [FleetLimitRow]) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("At a usage limit").font(.subheadline.weight(.semibold))
            ForEach(list.filter { ($0.limitedUntil ?? .distantPast) > stores.fleet.now }) { l in
                HStack {
                    Text("\(Self.name(l.agent)) on \(l.displayName)")
                    Spacer()
                    Text("until \(Format.limitClock(l.limitedUntil ?? Date(), now: stores.fleet.now))").foregroundStyle(SF.queueInk)
                }
                .font(.footnote)
            }
        }
        .padding(16)
        .card(cornerRadius: 20)
    }
}
