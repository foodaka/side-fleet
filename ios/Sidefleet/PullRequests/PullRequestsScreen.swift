import SidefleetKit
import SwiftUI

/// The pull requests your machines found on GitHub, and the tasks that made them.
struct PullRequestsScreen: View {
    @Environment(Stores.self) private var stores

    private var store: PullRequestsStore { stores.pullRequests }

    var body: some View {
        @Bindable var store = stores.pullRequests
        List {
            if let page = store.page {
                if page.prs.isEmpty {
                    ContentUnavailableView(page.machines.isEmpty ? "No machines yet" : "No pull requests yet", systemImage: "arrow.triangle.pull",
                                           description: Text(page.machines.isEmpty ? "Connect a machine with your checkouts and the GitHub CLI; your pull requests show up here." : "None by you in the GitHub repos your machines have. Open one from a finished task, and it shows here."))
                        .plainRow().padding(.top, 40)
                } else if store.filtered.isEmpty {
                    ContentUnavailableView {
                        Label("Nothing matches", systemImage: "line.3.horizontal.decrease")
                    } actions: {
                        if store.filterCount > 0 || store.show != .all {
                            Button("Clear filters") {
                                store.clearFilters()
                                store.show = .all
                            }
                            .buttonStyle(SecondaryButtonStyle())
                        }
                    }
                    .plainRow().padding(.top, 40)
                } else {
                    ForEach(store.groups) { g in
                        SectionTitle(g.title, count: g.prs.count).headingRow()
                        ForEach(g.prs) { PRRow(pr: $0).plainRow() }
                    }
                }
                status.plainRow(EdgeInsets(top: 14, leading: SF.margin, bottom: 24, trailing: SF.margin))
            } else if let error = store.error {
                ContentUnavailableView {
                    Label("Couldn’t load them", systemImage: "wifi.exclamationmark")
                } description: { Text(error) } actions: {
                    Button("Try again") { Task { await store.load() } }.buttonStyle(PrimaryButtonStyle())
                }
                .plainRow().padding(.top, 40)
            } else {
                ForEach(0..<6, id: \.self) { _ in SkeletonBar(height: 46).plainRow(EdgeInsets(top: 8, leading: SF.margin, bottom: 8, trailing: SF.margin)) }
            }
        }
        .listStyle(.plain)
        .ground()
        .navigationTitle("Pull requests")
        .searchable(text: $store.query, prompt: "Title, number, repo or branch")
        .textInputAutocapitalization(.never)
        .autocorrectionDisabled()
        .toolbar { ToolbarItem(placement: .topBarTrailing) { filters } }
        .refreshable { do { try await store.refresh() } catch { stores.toasts.error("Could not ask your machines", error) } }
        .task {
            await store.load()
            // While a machine is looking, its answer is seconds away.
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(store.looking ? 3 : 30))
                if !Task.isCancelled { await store.load() }
            }
        }
    }

    private var filters: some View {
        @Bindable var store = stores.pullRequests
        return Menu {
            Picker("Show", selection: $store.show) { ForEach(PullRequestsStore.Show.allCases, id: \.self) { Text($0.title).tag($0) } }
            Section {
                Toggle("Checks failing", isOn: $store.failing)
                Toggle("Changes requested", isOn: $store.changesRequested)
                Toggle("Hide drafts", isOn: $store.hideDrafts)
            }
            if store.repos.count > 1 {
                Picker("Repo", selection: $store.repo) {
                    Text("All repos").tag(String?.none)
                    ForEach(store.repos, id: \.self) { Text($0).tag(String?.some($0)) }
                }
                .pickerStyle(.menu)
            }
            Picker("Sort", selection: $store.sort) { ForEach(PullRequestsStore.Sort.allCases, id: \.self) { Text($0.title).tag($0) } }.pickerStyle(.menu)
        } label: {
            Image(systemName: store.filterCount > 0 || store.show != .all ? "line.3.horizontal.decrease.circle.fill" : "line.3.horizontal.decrease")
        }
        .accessibilityLabel("Filter and sort")
    }

    private var status: some View {
        VStack(alignment: .leading, spacing: 4) {
            if store.looking { Text("Your machines are looking on GitHub…") } else if let at = store.lastLooked { Text("Your machines looked \(Format.rel(at, now: stores.fleet.now)). Pull down to look again.") }
            ForEach(store.notes, id: \.self) { Text($0).foregroundStyle(SF.queueInk) }
        }
        .font(.footnote)
        .foregroundStyle(SF.muted)
    }
}

/// Opens its task when Sidefleet made it, else GitHub.
private struct PRRow: View {
    var pr: AuthoredPR
    @Environment(Stores.self) private var stores
    @Environment(\.openURL) private var openURL

    private func github() { if let u = URL(string: pr.url) { openURL(u) } }

    var body: some View {
        Button { if let id = pr.threadID { stores.open(id) } else { github() } } label: {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Image(systemName: PRStyle.symbol(pr.state, draft: pr.draft)).font(.subheadline.weight(.semibold)).foregroundStyle(PRStyle.ink(pr.state, draft: pr.draft)).frame(width: 20)
                    .accessibilityLabel(pr.draft ? "Draft" : pr.state)
                VStack(alignment: .leading, spacing: 5) {
                    Text(pr.title.replacingOccurrences(of: "`", with: "")).font(.body).foregroundStyle(SF.ink).lineLimit(2).multilineTextAlignment(.leading)
                    HStack(spacing: 6) {
                        Text("\(pr.repo.split(separator: "/").last.map(String.init) ?? pr.repo) #\(String(pr.number))").monospacedDigit().lineLimit(1)
                        marks
                        Spacer(minLength: 4)
                        DiffStatView(add: pr.additions, del: pr.deletions, style: .caption)
                    }
                    .font(.footnote)
                    .foregroundStyle(SF.muted)
                }
                Text(Format.ago(pr.updatedAt, now: stores.fleet.now)).font(.footnote).monospacedDigit().foregroundStyle(SF.faint)
            }
            .padding(.horizontal, SF.margin)
            .padding(.vertical, 11)
        }
        .buttonStyle(RowButtonStyle())
        .accessibilityElement(children: .combine)
        .contextMenu {
            if let id = pr.threadID { Button("Open the task", systemImage: "bubble.left") { stores.open(id) } }
            Button("View on GitHub", systemImage: "arrow.up.right.square", action: github)
            if let u = URL(string: pr.url) { ShareLink(item: u) }
        }
        .swipeActions(edge: .trailing) { Button("GitHub", systemImage: "arrow.up.right.square", action: github).tint(Color(rgb: 0x5b5a55)) }
    }

    @ViewBuilder private var marks: some View {
        if pr.state == "open" {
            if let c = pr.checks {
                mark(c.failed > 0 ? "xmark.circle.fill" : c.pending > 0 ? "clock" : "checkmark.circle", c.failed > 0 ? "\(c.failed) failing" : c.pending > 0 ? "running" : "passing", c.failed > 0 ? SF.errInk : c.pending > 0 ? SF.queueInk : SF.okInk)
            }
            if pr.review == "changes_requested" { mark("arrow.uturn.left", "changes", SF.queueInk) } else if pr.review == "approved" { mark("person.crop.circle.badge.checkmark", "approved", SF.okInk) }
        }
    }

    private func mark(_ symbol: String, _ text: String, _ color: Color) -> some View {
        HStack(spacing: 3) {
            Image(systemName: symbol).font(.caption)
            Text(text)
        }
        .foregroundStyle(color)
        .lineLimit(1)
    }
}
