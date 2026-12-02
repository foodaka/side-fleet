import SidefleetKit
import SwiftUI

/// In a task's thread: it waits because its agent is suspended on the machine that would run
/// it. Who did it and why, Reactivate for org owners, and the agent's page.
struct SuspendedRow: View {
    var block: SuspendedBlock
    @Environment(Stores.self) private var stores
    @State private var busy = false

    private var label: String { block.agentName ?? "\(Format.agentName(block.agent)) on \(block.machine)" }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: "nosign").foregroundStyle(SF.errInk)
                VStack(alignment: .leading, spacing: 3) {
                    Text(block.note).font(SF.font(13)).foregroundStyle(SF.ink)
                    if let detail = block.detail {
                        Text(detail).font(SF.font(12.5)).foregroundStyle(SF.muted)
                    }
                }
                .fixedSize(horizontal: false, vertical: true)
            }
            if let id = block.agentID {
                HStack(spacing: 8) {
                    if stores.fleet.isOwner {
                        Button(busy ? "Reactivating…" : "Reactivate \(label)") {
                            busy = true
                            Task {
                                await stores.fleet.reactivate(agentID: id, name: label)
                                busy = false
                            }
                        }
                        .buttonStyle(PrimaryButtonStyle(height: 26))
                        .disabled(busy)
                    } else {
                        Text("An org owner can reactivate it.").font(SF.font(12.5)).foregroundStyle(SF.muted)
                    }
                    Button("Open the agent") { stores.route = .control(.agent(id)) }
                        .buttonStyle(SecondaryButtonStyle(height: 26))
                }
                .padding(.leading, 22)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SF.errSoft.opacity(0.5), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .padding(.vertical, 4)
    }
}

/// In a task's thread: it waits because every slot on the machine that would run it is taken.
/// Which tasks hold them, and a link to one that waits for your approval.
struct BusyRow: View {
    var block: BusyBlock
    @Environment(Stores.self) private var stores

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "hourglass").font(.system(size: 12))
            VStack(alignment: .leading, spacing: 3) {
                Text(block.note + " It starts when a slot frees up.").fixedSize(horizontal: false, vertical: true)
                ForEach(block.holders.filter(\.waitingOnYou)) { h in
                    HStack(spacing: 4) {
                        Button("Answer “\(h.title)”") { stores.open(h.taskID) }.buttonStyle(LinkButtonStyle())
                        Text("to free its slot.")
                    }
                }
            }
        }
        .font(SF.font(12))
        .foregroundStyle(SF.muted)
        .padding(.bottom, 6)
    }
}

/// In a task's thread: it waits because the org enforces its policies and no machine that could
/// run it checks its agent's tool calls. What it takes to run it.
struct UncheckedRow: View {
    var block: UncheckedBlock

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "exclamationmark.shield").font(.system(size: 12)).foregroundStyle(SF.queueInk)
            Text(block.note).fixedSize(horizontal: false, vertical: true)
        }
        .font(SF.font(12))
        .foregroundStyle(SF.muted)
        .padding(.bottom, 6)
    }
}
