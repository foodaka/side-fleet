import AppKit
import SidefleetKit
import SwiftUI

extension Stores {
    /// Open a page of the web app (the control plane's pages live there), e.g. `#/control/policies`.
    func openWeb(_ fragment: String) {
        guard let base = controlURL?.absoluteString.trimmingCharacters(in: CharacterSet(charactersIn: "/")),
              let url = URL(string: "\(base)/\(fragment)") else {
            toasts.show("The control plane's pages are on its web page", detail: "Open the control plane's address in your browser.")
            return
        }
        NSWorkspace.shared.open(url)
    }
}

/// "What your policies saw": in watch mode, what Balanced would have asked about or stopped.
struct InsightCard: View {
    var insight: ControlInsight
    @Environment(Stores.self) private var stores
    @State private var busy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Watch only").font(SF.font(12.5)).foregroundStyle(SF.muted)
                Text("What your policies saw").font(SF.font(19, .semibold)).tracking(-0.2)
                Text(insight.sentence(now: stores.fleet.now)).font(SF.font(13)).foregroundStyle(SF.muted)
                    .frame(maxWidth: 640, alignment: .leading).fixedSize(horizontal: false, vertical: true)
            }
            .padding(.horizontal, 22)
            .padding(.top, 20)
            .padding(.bottom, 16)
            Divider()
            HStack(spacing: 0) {
                stat("Tasks", insight.tasks, SF.ink)
                stat("Commands checked", insight.checked, SF.ink)
                stat("Would need your OK", insight.wouldNeedApproval, SF.queueInk)
                stat("Would be blocked", insight.wouldDeny, SF.errInk)
            }
            Divider()
            ForEach(Array(insight.items.enumerated()), id: \.offset) { i, item in
                if i > 0 { Divider() }
                row(item)
            }
            HStack(spacing: 8) {
                Button("Turn on Balanced") {
                    busy = true
                    Task {
                        await stores.fleet.setEnforcement(.balanced)
                        busy = false
                    }
                }
                .buttonStyle(PrimaryButtonStyle())
                .disabled(busy || !stores.fleet.isOwner)
                .help(stores.fleet.isOwner ? "Enforce the Balanced rules from the next task" : "An org owner changes the safety level")
                Button("Review the rules") { stores.openWeb("#/control/policies") }
                    .buttonStyle(SecondaryButtonStyle())
                    .help("Opens the policies on the web page")
                Button("Keep watching") { stores.fleet.dismissInsight() }
                    .buttonStyle(QuietButtonStyle())
                Spacer(minLength: 8)
                Text("Balanced asks you on this page, your phone, or in chat.").font(SF.font(12)).foregroundStyle(SF.muted)
            }
            .padding(.horizontal, 22)
            .padding(.vertical, 14)
            .background(SF.background)
        }
        .card(cornerRadius: 14)
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("What your policies saw")
    }

    private func stat(_ title: String, _ value: Int, _ color: Color) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(SF.font(12)).foregroundStyle(SF.muted)
            Text(value.formatted()).font(SF.font(22, .semibold)).monospacedDigit().foregroundStyle(color)
        }
        .padding(.horizontal, 22)
        .padding(.vertical, 14)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func row(_ item: InsightItem) -> some View {
        HStack(spacing: 14) {
            ToneChip(text: item.label, tone: item.wouldBlock ? .err : .warn).frame(minWidth: 140, alignment: .leading)
            VStack(alignment: .leading, spacing: 2) {
                Text(item.command).font(SF.mono(12.5)).lineLimit(2)
                Text("Task “\(item.task)” · rule: \(item.policy?.name ?? "Default deny")").font(SF.font(12)).foregroundStyle(SF.muted).lineLimit(1)
            }
            Spacer(minLength: 8)
            if let run = item.runID {
                Button("Open task") { stores.open(run) }.buttonStyle(.plain).font(SF.font(12.5)).foregroundStyle(SF.muted)
            }
        }
        .padding(.horizontal, 22)
        .padding(.vertical, 12)
    }
}
