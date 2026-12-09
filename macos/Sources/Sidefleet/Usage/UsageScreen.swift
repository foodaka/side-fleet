import SidefleetKit
import SwiftUI

/// Model spend, token volume, cache savings, and fleet limits across connected machines.
struct UsageScreen: View {
    @Environment(Stores.self) private var stores
    @State private var inspectedModel: ModelUsageRow?
    @State private var pricesOpen = false
    @State private var priceFocusModel: String?

    private var store: UsageStore { stores.usage }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                header
                if store.metric != .limits { filterBar }
                content
            }
            .column(SF.wideColumn)
            .padding(.horizontal, 28)
            .padding(.top, 20)
            .padding(.bottom, 28)
            .frame(maxWidth: .infinity, alignment: .top)
        }
        .background(SF.background)
        .task(id: reloadKey) { await store.load() }
        .sheet(item: $inspectedModel) { model in
            ModelDetailSheet(
                model: model,
                series: store.data?.modelSeries[model.id] ?? [],
                hourly: store.period == .day,
                metric: store.metric
            ) {
                inspectedModel = nil
                priceFocusModel = model.model
                pricesOpen = true
            }
        }
        .sheet(isPresented: $pricesOpen) {
            ModelPricesSheet(store: store, focusModel: priceFocusModel)
        }
    }

    private var reloadKey: String {
        [
            stores.fleet.orgID ?? "",
            String(store.period.rawValue),
            store.selectedMachines.sorted().joined(separator: ","),
            store.selectedAgents.sorted().joined(separator: ","),
            store.selectedRepos.sorted().joined(separator: ","),
            store.focusedAgent ?? "",
        ].joined(separator: "|")
    }

    private var header: some View {
        @Bindable var store = store
        return HStack(alignment: .bottom, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Usage").font(SF.font(22, .semibold)).tracking(-0.3)
                Text("Model spend, token volume, cache savings, and fleet limits across your machines.")
                    .font(SF.font(13))
                    .foregroundStyle(SF.muted)
            }
            Spacer(minLength: 12)
            HStack(spacing: 8) {
                if store.metric != .limits {
                    Picker("Period", selection: $store.period) {
                        ForEach(UsageStore.Period.allCases) { p in
                            Text(p.label).tag(p)
                        }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .frame(width: 176)
                }
                Picker("Metric", selection: $store.metric) {
                    ForEach(UsageStore.Metric.allCases) { m in
                        Text(m.rawValue).tag(m)
                    }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .frame(width: 186)

                Button {
                    priceFocusModel = nil
                    pricesOpen = true
                } label: {
                    Label("Model prices", systemImage: "dollarsign.circle")
                        .font(SF.font(12, .medium))
                }
                .buttonStyle(SecondaryButtonStyle(height: 28))

                Button {
                    Task { await store.load() }
                } label: {
                    Image(systemName: "arrow.clockwise")
                        .font(.system(size: 12, weight: .medium))
                }
                .buttonStyle(SecondaryButtonStyle(height: 28))
                .disabled(store.loading)
                .accessibilityLabel("Refresh usage")
            }
        }
    }

    private var filterBar: some View {
        HStack(spacing: 8) {
            Menu {
                Button("All machines") { store.selectedMachines.removeAll() }
                Divider()
                ForEach(store.data?.filters.machines ?? []) { m in
                    Button {
                        toggle(&store.selectedMachines, m.workerID)
                    } label: {
                        HStack {
                            Text(m.displayName)
                            if store.selectedMachines.contains(m.workerID) { Image(systemName: "checkmark") }
                        }
                    }
                }
            } label: {
                filterLabel("Machine", store.selectedMachines.isEmpty ? "All machines" : "\(store.selectedMachines.count) selected")
            }
            .menuStyle(.borderlessButton)
            .fixedSize()

            Menu {
                Button("All agents") {
                    store.selectedAgents.removeAll()
                    store.focusedAgent = nil
                }
                Divider()
                ForEach(store.data?.filters.agents ?? [], id: \.self) { a in
                    Button {
                        store.focusedAgent = nil
                        toggle(&store.selectedAgents, a)
                    } label: {
                        HStack {
                            Text(Format.agentName(AgentID(rawValue: a) ?? .claude))
                            if store.selectedAgents.contains(a) { Image(systemName: "checkmark") }
                        }
                    }
                }
            } label: {
                filterLabel("Agents", store.selectedAgents.isEmpty ? "All agents" : "\(store.selectedAgents.count) selected")
            }
            .menuStyle(.borderlessButton)
            .fixedSize()

            Menu {
                Button("All repos") { store.selectedRepos.removeAll() }
                Divider()
                ForEach(store.data?.filters.repos ?? [], id: \.self) { r in
                    Button {
                        toggle(&store.selectedRepos, r)
                    } label: {
                        HStack {
                            Text(Format.repoLabel(r))
                            if store.selectedRepos.contains(r) { Image(systemName: "checkmark") }
                        }
                    }
                }
            } label: {
                filterLabel("Repo", store.selectedRepos.isEmpty ? "All repos" : "\(store.selectedRepos.count) selected")
            }
            .menuStyle(.borderlessButton)
            .fixedSize()

            if store.hasFilters {
                Button("Reset") { store.resetFilters() }
                    .buttonStyle(SecondaryButtonStyle(height: 28))
            }
            Spacer()
            if let d = store.data {
                Text(d.resolution == "hour" ? "Past 24 hours (hourly)" : "Past \(d.days) days")
                    .font(SF.font(12))
                    .foregroundStyle(SF.muted)
                    .monospacedDigit()
            }
        }
    }

    private func filterLabel(_ prefix: String, _ value: String) -> some View {
        HStack(spacing: 5) {
            Text(prefix).foregroundStyle(SF.muted)
            Text(value).foregroundStyle(SF.ink).fontWeight(.medium)
            Image(systemName: "chevron.down").font(.system(size: 9, weight: .semibold)).foregroundStyle(SF.faint)
        }
        .font(SF.font(12))
        .padding(.horizontal, 10)
        .frame(height: 28)
        .background(SF.card, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(SF.border))
    }

    private func toggle(_ set: inout Set<String>, _ value: String) {
        if set.contains(value) { set.remove(value) } else { set.insert(value) }
    }

    @ViewBuilder private var content: some View {
        if let err = store.error, store.data == nil {
            Text("Could not load usage: \(err)")
                .font(SF.font(13))
                .foregroundStyle(SF.muted)
                .padding(20)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SF.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SF.border))
        } else if store.metric == .limits {
            limitsView
        } else if let data = store.data {
            if data.totals.runs == 0 && !store.hasFilters {
                VStack(spacing: 8) {
                    Text("No usage recorded in the last \(store.period.label).")
                        .font(SF.font(14, .medium))
                    Text("Finish a task with Claude Code, Codex, Antigravity, or opencode and token counts, cache hit rates, and estimated costs will appear here.")
                        .font(SF.font(12.5))
                        .foregroundStyle(SF.muted)
                        .multilineTextAlignment(.center)
                        .frame(maxWidth: 440)
                }
                .padding(.vertical, 48)
                .frame(maxWidth: .infinity)
                .background(SF.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SF.border))
            } else {
                heroCard(data)
                totalsStrip(data.totals)
                breakdownCard(data)
            }
        } else {
            ProgressView().frame(maxWidth: .infinity).padding(.vertical, 48)
        }
    }

    private func heroCard(_ data: UsageResponse) -> some View {
        let isTok = store.metric == .tokens
        return HStack(alignment: .top, spacing: 0) {
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(isTok ? UsageFormat.tokens(data.totals.tokens) : UsageFormat.usd(data.totals.costUsd))
                        .font(SF.font(32, .semibold))
                        .monospacedDigit()
                        .tracking(-0.6)
                    Text("\(data.totals.runs) runs · \(data.totals.threads) threads\(isTok ? "" : " · API estimate")")
                        .font(SF.font(11.5))
                        .foregroundStyle(SF.muted)
                        .monospacedDigit()
                }

                VStack(spacing: 4) {
                    ForEach(store.sortedAgents) { a in
                        let focused = store.focusedAgent == a.agent
                        let share = isTok ? a.tokenShare : a.costShare
                        Button {
                            store.focusedAgent = focused ? nil : a.agent
                        } label: {
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 6) {
                                    Circle().fill(agentColor(a.agent)).frame(width: 7, height: 7)
                                    AgentIcon(agent: AgentID(rawValue: a.agent) ?? .claude, size: 13)
                                    Text(Format.agentName(AgentID(rawValue: a.agent) ?? .claude))
                                        .font(SF.font(12.5, .medium))
                                        .foregroundStyle(SF.ink)
                                    Text("\(a.runs)")
                                        .font(SF.font(11))
                                        .foregroundStyle(SF.faint)
                                        .monospacedDigit()
                                    Spacer()
                                    Text(isTok ? UsageFormat.tokens(a.tokens) : UsageFormat.usd(a.costUsd))
                                        .font(SF.font(12.5, .semibold))
                                        .foregroundStyle(SF.ink)
                                        .monospacedDigit()
                                }
                                Text(isTok
                                     ? "\(UsageFormat.percent(share)) of tokens · \(UsageFormat.usd(a.costUsd))"
                                     : "\(UsageFormat.percent(share)) of cost · \(UsageFormat.tokens(a.tokens)) tokens")
                                    .font(SF.font(11))
                                    .foregroundStyle(SF.muted)
                                    .monospacedDigit()
                                    .padding(.leading, 13)
                            }
                            .padding(.horizontal, 8)
                            .padding(.vertical, 6)
                            .background(focused ? SF.hover : .clear, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
            .padding(20)
            .frame(width: 268, alignment: .leading)

            Rectangle().fill(SF.border).frame(width: 1)

            VStack(alignment: .leading, spacing: 10) {
                // Side by side when the card is wide enough, otherwise the legend
                // drops under the title so agent names never wrap mid-word.
                ViewThatFits(in: .horizontal) {
                    HStack {
                        chartTitle(data, isTok)
                        Spacer(minLength: 16)
                        chartLegend
                    }
                    VStack(alignment: .leading, spacing: 6) {
                        chartTitle(data, isTok)
                        chartLegend
                    }
                }
                UsageAreaChart(
                    points: data.series,
                    agents: store.sortedAgents.map(\.agent),
                    useTokens: isTok
                )
                .frame(height: 210)
            }
            .padding(20)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(SF.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SF.border))
    }

    private func chartTitle(_ data: UsageResponse, _ isTok: Bool) -> some View {
        Text("\(data.resolution == "hour" ? "Hourly" : "Daily") \(isTok ? "processed tokens" : "API-equivalent cost")")
            .font(SF.font(13, .semibold))
            .fixedSize()
    }

    private var chartLegend: some View {
        HStack(spacing: 10) {
            ForEach(store.sortedAgents) { a in
                HStack(spacing: 5) {
                    Circle().fill(agentColor(a.agent)).frame(width: 7, height: 7)
                    Text(Format.agentName(AgentID(rawValue: a.agent) ?? .claude))
                        .font(SF.font(11))
                        .foregroundStyle(SF.muted)
                }
                .fixedSize()
            }
        }
    }

    private func totalsStrip(_ t: UsageTotals) -> some View {
        let hit = UsageFormat.cacheHitRate(input: t.inputTokens, cacheRead: t.cacheReadTokens, cacheWrite: t.cacheWriteTokens)
        return HStack(spacing: 0) {
            kpiCell("Processed tokens", UsageFormat.tokens(t.tokens), "\(t.runs) agent runs", SF.faint)
            kpiCell("Cached input", UsageFormat.tokens(t.cacheReadTokens), hit.map { "\(UsageFormat.percent($0)) cache hit" } ?? "No cached input", SF.okInk)
            kpiCell("Uncached input", UsageFormat.tokens(t.inputTokens), "\(UsageFormat.tokens(t.cacheWriteTokens)) cache writes", SF.faint)
            kpiCell("Output", UsageFormat.tokens(t.outputTokens), "\(UsageFormat.tokens(t.reasoningTokens)) reasoning", SF.faint)
            kpiCell("Cache savings", UsageFormat.usd(t.cacheSavingsUsd), "vs uncached rates", SF.faint, last: true)
        }
        .background(SF.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SF.border))
    }

    private func kpiCell(_ label: String, _ value: String, _ note: String, _ noteColor: Color, last: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(label).font(SF.font(11.5)).foregroundStyle(SF.muted)
            Text(value).font(SF.font(20, .semibold)).monospacedDigit().tracking(-0.3)
            Text(note).font(SF.font(11)).foregroundStyle(noteColor).monospacedDigit()
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(alignment: .trailing) {
            if !last { Rectangle().fill(SF.border).frame(width: 1) }
        }
    }

    private func breakdownCard(_ data: UsageResponse) -> some View {
        @Bindable var store = store
        let isTok = store.metric == .tokens
        return VStack(spacing: 0) {
            HStack {
                Text("Breakdown").font(SF.font(14, .semibold))
                if store.breakdown == .model {
                    Text("Click a model to inspect").font(SF.font(12)).foregroundStyle(SF.muted)
                }
                Spacer()
                Picker("Breakdown", selection: $store.breakdown) {
                    Text("Model").tag(UsageStore.Breakdown.model)
                    Text(data.resolution == "hour" ? "Hour" : "Day").tag(UsageStore.Breakdown.time)
                    Text("Repo").tag(UsageStore.Breakdown.repo)
                    Text("Machine").tag(UsageStore.Breakdown.machine)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .frame(width: 240)
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 12)
            .overlay(alignment: .bottom) { Rectangle().fill(SF.border).frame(height: 1) }

            switch store.breakdown {
            case .model:
                modelRows(data, isTok: isTok)
            case .time:
                timeRows(data, isTok: isTok)
            case .repo:
                repoRows(data, isTok: isTok)
            case .machine:
                machineRows(data, isTok: isTok)
            }
        }
        .background(SF.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SF.border))
    }

    private func modelRows(_ data: UsageResponse, isTok: Bool) -> some View {
        let models = store.sortedModels
        let peak = max(1.0, models.map { isTok ? Double($0.tokens) : $0.costUsd }.max() ?? 1.0)
        return VStack(spacing: 0) {
            ForEach(Array(models.enumerated()), id: \.element.id) { idx, m in
                let val = isTok ? Double(m.tokens) : m.costUsd
                let hit = UsageFormat.cacheHitRate(input: m.inputTokens, cacheRead: m.cacheReadTokens, cacheWrite: m.cacheWriteTokens)
                let share = isTok ? m.tokenShare : (m.unpriced ? nil : m.costShare)
                Button {
                    inspectedModel = m
                } label: {
                    HStack(spacing: 12) {
                        Text("\(idx + 1)").font(SF.font(11.5)).foregroundStyle(SF.faint).frame(width: 20, alignment: .leading).monospacedDigit()
                        VStack(alignment: .leading, spacing: 5) {
                            HStack(spacing: 6) {
                                AgentIcon(agent: AgentID(rawValue: m.agent) ?? .claude, size: 13)
                                Text(m.model).font(SF.mono(12.5, .medium)).foregroundStyle(SF.ink)
                                Text(Format.agentName(AgentID(rawValue: m.agent) ?? .claude))
                                    .font(SF.font(10.5))
                                    .foregroundStyle(SF.muted)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 1)
                                    .background(SF.fill, in: RoundedRectangle(cornerRadius: 4))
                            }
                            if val > 0 {
                                GeometryReader { g in
                                    ZStack(alignment: .leading) {
                                        Capsule().fill(SF.border.opacity(0.6))
                                        Capsule().fill(agentColor(m.agent)).frame(width: max(6, g.size.width * CGFloat(val / peak)))
                                    }
                                }
                                .frame(width: 180, height: 3)
                            }
                        }
                        Spacer()
                        Text("\(m.runs) runs").font(SF.font(12)).foregroundStyle(SF.muted).frame(width: 64, alignment: .trailing).monospacedDigit()
                        Text(hit.map(UsageFormat.percent) ?? "–").font(SF.font(12)).foregroundStyle(SF.muted).frame(width: 52, alignment: .trailing).monospacedDigit()
                        if m.unpriced {
                            HStack(spacing: 6) {
                                Text("Unpriced").font(SF.font(12)).foregroundStyle(SF.faint)
                                Button("Set price") {
                                    priceFocusModel = m.model
                                    pricesOpen = true
                                }
                                .buttonStyle(SecondaryButtonStyle(height: 22))
                            }
                            .frame(width: 126, alignment: .trailing)
                        } else {
                            Text(UsageFormat.usd(m.costUsd))
                                .font(SF.font(12.5, .medium))
                                .foregroundStyle(SF.ink)
                                .frame(width: 84, alignment: .trailing)
                                .monospacedDigit()
                        }
                        Text(share.map(UsageFormat.percent) ?? "–").font(SF.font(12)).foregroundStyle(SF.muted).frame(width: 48, alignment: .trailing).monospacedDigit()
                        Text(UsageFormat.tokens(m.tokens)).font(SF.font(12)).foregroundStyle(SF.muted).frame(width: 68, alignment: .trailing).monospacedDigit()
                    }
                    .padding(.horizontal, 18)
                    .padding(.vertical, 10)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .overlay(alignment: .bottom) {
                    if idx < models.count - 1 { Rectangle().fill(SF.border.opacity(0.6)).frame(height: 1) }
                }
            }
        }
    }

    private func timeRows(_ data: UsageResponse, isTok: Bool) -> some View {
        let active = data.series.reversed().filter { $0.tokens > 0 || $0.costUsd > 0 }
        return VStack(spacing: 0) {
            ForEach(Array(active.enumerated()), id: \.element.id) { idx, p in
                HStack(spacing: 12) {
                    Text(p.bucket).font(SF.mono(12, .medium)).foregroundStyle(SF.ink)
                    Spacer()
                    Text(UsageFormat.usd(p.costUsd)).font(SF.font(12.5, .medium)).foregroundStyle(SF.ink).frame(width: 86, alignment: .trailing).monospacedDigit()
                    Text(UsageFormat.tokens(p.tokens)).font(SF.font(12)).foregroundStyle(SF.muted).frame(width: 72, alignment: .trailing).monospacedDigit()
                }
                .padding(.horizontal, 18)
                .padding(.vertical, 9)
                .overlay(alignment: .bottom) {
                    if idx < active.count - 1 { Rectangle().fill(SF.border.opacity(0.6)).frame(height: 1) }
                }
            }
        }
    }

    private func repoRows(_ data: UsageResponse, isTok: Bool) -> some View {
        let repos = store.sortedRepos
        return VStack(spacing: 0) {
            ForEach(Array(repos.enumerated()), id: \.element.id) { idx, r in
                HStack(spacing: 12) {
                    Text("\(idx + 1)").font(SF.font(11.5)).foregroundStyle(SF.faint).frame(width: 20, alignment: .leading).monospacedDigit()
                    Text(Format.repoLabel(r.repo)).font(SF.mono(12.5, .medium)).foregroundStyle(SF.ink)
                    Spacer()
                    Text("\(r.models) models").font(SF.font(12)).foregroundStyle(SF.muted).monospacedDigit()
                    Text("\(r.runs) runs").font(SF.font(12)).foregroundStyle(SF.muted).frame(width: 68, alignment: .trailing).monospacedDigit()
                    Text(UsageFormat.usd(r.costUsd)).font(SF.font(12.5, .medium)).foregroundStyle(SF.ink).frame(width: 84, alignment: .trailing).monospacedDigit()
                    Text(UsageFormat.tokens(r.tokens)).font(SF.font(12)).foregroundStyle(SF.muted).frame(width: 68, alignment: .trailing).monospacedDigit()
                }
                .padding(.horizontal, 18)
                .padding(.vertical, 10)
                .overlay(alignment: .bottom) {
                    if idx < repos.count - 1 { Rectangle().fill(SF.border.opacity(0.6)).frame(height: 1) }
                }
            }
        }
    }

    private func machineRows(_ data: UsageResponse, isTok: Bool) -> some View {
        let machines = store.sortedMachines
        return VStack(spacing: 0) {
            ForEach(Array(machines.enumerated()), id: \.element.id) { idx, m in
                HStack(spacing: 12) {
                    Text("\(idx + 1)").font(SF.font(11.5)).foregroundStyle(SF.faint).frame(width: 20, alignment: .leading).monospacedDigit()
                    StatusDot(status: m.online ? .online : .offline)
                    Text(m.displayName).font(SF.font(12.5, .medium)).foregroundStyle(SF.ink)
                    Spacer()
                    HStack(spacing: 5) {
                        ForEach(m.agents, id: \.self) { ag in
                            AgentIcon(agent: AgentID(rawValue: ag) ?? .claude, size: 12)
                        }
                    }
                    Text("\(m.runs) runs").font(SF.font(12)).foregroundStyle(SF.muted).frame(width: 68, alignment: .trailing).monospacedDigit()
                    Text(UsageFormat.usd(m.costUsd)).font(SF.font(12.5, .medium)).foregroundStyle(SF.ink).frame(width: 84, alignment: .trailing).monospacedDigit()
                    Text(UsageFormat.tokens(m.tokens)).font(SF.font(12)).foregroundStyle(SF.muted).frame(width: 68, alignment: .trailing).monospacedDigit()
                }
                .padding(.horizontal, 18)
                .padding(.vertical, 10)
                .overlay(alignment: .bottom) {
                    if idx < machines.count - 1 { Rectangle().fill(SF.border.opacity(0.6)).frame(height: 1) }
                }
            }
        }
    }

    private var limitsView: some View {
        let grouped = Dictionary(grouping: store.data?.limits ?? [], by: \.workerID)
        let keys = grouped.keys.sorted()
        return VStack(alignment: .leading, spacing: 14) {
            Text("Automatic limit routing: when an agent hits its account limit on one machine, Sidefleet pauses that agent there until reset and routes tasks to other machines.")
                .font(SF.font(12.5))
                .foregroundStyle(SF.runInk)
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SF.runSoft, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(SF.run.opacity(0.25)))

            LazyVGrid(columns: [GridItem(.adaptive(minimum: 300), spacing: 14)], spacing: 14) {
                ForEach(keys, id: \.self) { wid in
                    let rows = grouped[wid] ?? []
                    if let first = rows.first {
                        VStack(alignment: .leading, spacing: 10) {
                            HStack {
                                StatusDot(status: first.online ? .online : .offline)
                                Text(first.displayName).font(SF.font(14, .semibold))
                                Spacer()
                                Text(first.online ? "Online" : "Offline").font(SF.font(12)).foregroundStyle(SF.muted)
                            }
                            ForEach(rows) { r in
                                HStack {
                                    AgentIcon(agent: AgentID(rawValue: r.agent) ?? .claude, size: 13)
                                    Text(Format.agentName(AgentID(rawValue: r.agent) ?? .claude)).font(SF.font(12.5, .medium))
                                    Spacer()
                                    if r.signedOut {
                                        Text("Signed out")
                                            .font(SF.font(11, .medium))
                                            .foregroundStyle(SF.errInk)
                                            .padding(.horizontal, 8)
                                            .padding(.vertical, 2)
                                            .background(SF.errSoft, in: Capsule())
                                    } else if let until = r.limitedUntil {
                                        Text("Limit hit · resets \(until, style: .relative)")
                                            .font(SF.font(11, .medium))
                                            .foregroundStyle(SF.queueInk)
                                            .padding(.horizontal, 8)
                                            .padding(.vertical, 2)
                                            .background(SF.queueSoft, in: Capsule())
                                    } else {
                                        Text("Available")
                                            .font(SF.font(11, .medium))
                                            .foregroundStyle(SF.okInk)
                                            .padding(.horizontal, 8)
                                            .padding(.vertical, 2)
                                            .background(SF.okSoft, in: Capsule())
                                    }
                                }
                                .padding(.horizontal, 10)
                                .padding(.vertical, 7)
                                .background(SF.background, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                                .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(SF.border))
                            }
                        }
                        .padding(16)
                        .background(SF.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SF.border))
                    }
                }
            }
        }
    }
}

private func agentColor(_ agent: String) -> Color {
    switch agent {
    case "claude": Color(rgb: 0xd97757)
    case "codex": SF.ink
    case "antigravity": SF.run
    case "opencode": Color.adaptive(0x3b82b6, 0x5ba4d9)
    default: SF.muted
    }
}

private struct UsageAreaChart: View {
    var points: [SeriesPoint]
    var agents: [String]
    var useTokens: Bool

    var body: some View {
        let peak = max(1e-9, points.flatMap { p in
            agents.map { a in
                let b = p.byAgent[a]
                return useTokens ? Double(b?.tokens ?? 0) : (b?.costUsd ?? 0)
            }
        }.max() ?? 0)
        let maxVal = UsageFormat.niceMax(peak)
        let ticks = [maxVal, maxVal * 2 / 3, maxVal / 3, 0]

        HStack(spacing: 8) {
            VStack {
                ForEach(ticks, id: \.self) { t in
                    Text(t == 0 ? "0" : (useTokens ? UsageFormat.tokens(Int64(t)) : UsageFormat.usd(t)))
                        .font(SF.font(10.5))
                        .foregroundStyle(SF.faint)
                        .monospacedDigit()
                    if t != 0 { Spacer() }
                }
            }
            .frame(width: 48, alignment: .trailing)

            GeometryReader { g in
                let w = g.size.width
                let h = g.size.height
                let step = points.count > 1 ? w / CGFloat(points.count - 1) : w
                ZStack {
                    ForEach(0..<4, id: \.self) { i in
                        let y = h * CGFloat(i) / 3.0
                        Path { p in
                            p.move(to: CGPoint(x: 0, y: y))
                            p.addLine(to: CGPoint(x: w, y: y))
                        }
                        .stroke(SF.border, lineWidth: 1)
                    }
                    ForEach(agents, id: \.self) { agent in
                        let pts: [CGPoint] = points.enumerated().map { idx, p in
                            let b = p.byAgent[agent]
                            let v = useTokens ? Double(b?.tokens ?? 0) : (b?.costUsd ?? 0)
                            let y = h - CGFloat(v / maxVal) * max(1, h - 8)
                            return CGPoint(x: CGFloat(idx) * step, y: y)
                        }
                        if pts.count > 1 {
                            Path { path in
                                path.move(to: pts[0])
                                for p in pts.dropFirst() { path.addLine(to: p) }
                                path.addLine(to: CGPoint(x: pts.last!.x, y: h))
                                path.addLine(to: CGPoint(x: pts[0].x, y: h))
                                path.closeSubpath()
                            }
                            .fill(agentColor(agent).opacity(0.11))

                            Path { path in
                                path.move(to: pts[0])
                                for p in pts.dropFirst() { path.addLine(to: p) }
                            }
                            .stroke(agentColor(agent), lineWidth: 2)
                        }
                    }
                }
            }
        }
    }
}

private struct ModelDetailSheet: View {
    @Environment(\.dismiss) private var dismiss
    var model: ModelUsageRow
    var series: [ModelSeriesPoint]
    var hourly: Bool
    var metric: UsageStore.Metric
    var onEditPrice: () -> Void

    var body: some View {
        let hit = UsageFormat.cacheHitRate(input: model.inputTokens, cacheRead: model.cacheReadTokens, cacheWrite: model.cacheWriteTokens)
        let perM = UsageFormat.costPerMillion(costUsd: model.costUsd, tokens: model.tokens, unpriced: model.unpriced)
        return VStack(alignment: .leading, spacing: 18) {
            HStack {
                HStack(spacing: 8) {
                    AgentIcon(agent: AgentID(rawValue: model.agent) ?? .claude, size: 16)
                    Text(model.model).font(SF.mono(15, .semibold))
                }
                Spacer()
                Button("Done") { dismiss() }.buttonStyle(PrimaryButtonStyle(height: 28))
            }
            HStack(spacing: 10) {
                detailBox("Cost", model.unpriced ? "Unpriced" : UsageFormat.usd(model.costUsd))
                detailBox("Tokens", UsageFormat.tokens(model.tokens))
                detailBox("Per 1M", perM.map(UsageFormat.usd) ?? "–")
                detailBox("Cache hit", hit.map(UsageFormat.percent) ?? "–")
            }
            HStack {
                Text("Saved \(UsageFormat.usd(model.cacheSavingsUsd)) via prompt caching · \(model.runs) runs")
                    .font(SF.font(12))
                    .foregroundStyle(SF.muted)
                Spacer()
                Button(model.unpriced ? "Set price" : "Edit price") { onEditPrice() }
                    .buttonStyle(SecondaryButtonStyle(height: 28))
            }
        }
        .padding(22)
        .frame(width: 560)
        .background(SF.card)
    }

    private func detailBox(_ label: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(SF.font(11.5)).foregroundStyle(SF.muted)
            Text(value).font(SF.font(18, .semibold)).monospacedDigit()
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SF.background, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(SF.border))
    }
}

private struct ModelPricesSheet: View {
    @Environment(\.dismiss) private var dismiss
    var store: UsageStore
    var focusModel: String?
    @State private var modelName = ""
    @State private var inputRate = ""
    @State private var cacheRate = ""
    @State private var outputRate = ""
    @State private var busy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Model prices (USD per 1M tokens)").font(SF.font(15, .semibold))
            Text("Set custom API-equivalent rates for local or unlisted models.")
                .font(SF.font(12.5))
                .foregroundStyle(SF.muted)

            VStack(alignment: .leading, spacing: 8) {
                TextField("Model ID (e.g. ollama/qwen3-coder:32b)", text: $modelName)
                    .textFieldStyle(.roundedBorder)
                    .font(SF.mono(12))
                HStack(spacing: 8) {
                    TextField("Input $/1M", text: $inputRate).textFieldStyle(.roundedBorder)
                    TextField("Cache read $/1M", text: $cacheRate).textFieldStyle(.roundedBorder)
                    TextField("Output $/1M", text: $outputRate).textFieldStyle(.roundedBorder)
                }
            }

            HStack {
                Button("Reset all") {
                    Task {
                        busy = true
                        try? await store.deletePrice()
                        busy = false
                        dismiss()
                    }
                }
                .buttonStyle(SecondaryButtonStyle(height: 28))
                .disabled(busy)
                Spacer()
                Button("Cancel") { dismiss() }.buttonStyle(SecondaryButtonStyle(height: 28))
                Button("Save price") {
                    guard !modelName.trimmingCharacters(in: .whitespaces).isEmpty else { return }
                    Task {
                        busy = true
                        try? await store.savePrice(
                            model: modelName.trimmingCharacters(in: .whitespaces),
                            inputPerM: Double(inputRate) ?? 0,
                            outputPerM: Double(outputRate) ?? 0,
                            cacheReadM: Double(cacheRate)
                        )
                        busy = false
                        dismiss()
                    }
                }
                .buttonStyle(PrimaryButtonStyle(height: 28))
                .disabled(busy || modelName.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .padding(22)
        .frame(width: 480)
        .background(SF.card)
        .onAppear {
            if let focusModel {
                modelName = focusModel
                if let m = store.data?.models.first(where: { $0.model == focusModel }), let r = m.rate {
                    inputRate = String(r.inputPerM)
                    cacheRate = String(r.cacheReadM)
                    outputRate = String(r.outputPerM)
                }
            }
        }
    }
}
