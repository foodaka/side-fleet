import SidefleetKit
import SwiftUI

/// The append-only record: its integrity, the records, and one investigated in full.
struct AuditScreen: View {
    @Environment(Stores.self) private var stores
    @State private var selected: String?
    @State private var query = ""
    @State private var exporting = false

    private var control: ControlStore { stores.control }
    private var records: [AuditRecord] { control.audit?.records ?? [] }
    private var current: AuditRecord? { records.first { $0.id == selected } ?? records.first }

    var body: some View {
        CPPage(title: "Audit log", detail: "Append-only record of every registration, policy change, approval, suspension and revocation.") {
            let locked = !control.entitlements.auditExport
            HStack(spacing: 8) {
                if locked { PlanChip() }
                Group {
                    Button { export("csv") } label: { Label("Export CSV", systemImage: locked ? "lock" : "arrow.down.doc") }
                    Button { export("jsonl") } label: { Label("Export JSONL", systemImage: locked ? "lock" : "arrow.down.doc") }
                }
                .buttonStyle(SecondaryButtonStyle())
                .disabled(exporting || locked)
                .help(locked ? Entitlements.auditExportLine : "")
            }
        } content: {
            if !control.entitlements.auditExport { PlanLine(text: Entitlements.auditExportLine) }
            integrity
            if control.audit == nil {
                ProgressView().frame(maxWidth: .infinity).padding(40)
            } else if records.isEmpty {
                CPEmpty(symbol: "list.bullet.rectangle", title: query.isEmpty ? "No records yet" : "No records match",
                        detail: "Turning on a safety level, registering agents, approvals, denied calls and suspensions are recorded here, each linked to the one before.")
            } else {
                HStack(alignment: .top, spacing: 12) {
                    table.frame(minWidth: 520)
                    investigate.frame(width: 340)
                }
            }
        }
        .task(id: "\(stores.fleet.org?.id ?? "")|\(query)") {
            // Typing settles before it asks.
            try? await Task.sleep(for: .milliseconds(300))
            control.auditQuery = query
            await control.loadAudit()
        }
    }

    private var integrity: some View {
        HStack(spacing: 14) {
            if let v = control.verification {
                if v.intact {
                    CPChip(label: Labelled("Chain intact", .ok))
                } else {
                    CPChip(label: Labelled("Chain broken at record #\(v.brokenAt ?? 0)", .err))
                }
                (Text(Format.plural(v.records, "record")).foregroundColor(SF.ink).fontWeight(.medium)
                    + Text(" · each one carries the hash of the record before it, so an edit or deletion breaks the chain. Last verified at \(CPTime.clock(v.verifiedAt))."))
                    .font(SF.font(12.5))
                    .foregroundStyle(SF.muted)
                    .fixedSize(horizontal: false, vertical: true)
                Button {
                    Task { await control.verify() }
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .buttonStyle(LinkButtonStyle())
                .help("Verify the chain again")
            } else {
                ProgressView().controlSize(.small)
                Text("Checking the chain…").font(SF.font(12.5)).foregroundStyle(SF.muted)
            }
            Spacer(minLength: 8)
            TextField("Search records", text: $query)
                .textFieldStyle(.roundedBorder)
                .frame(width: 240)
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 14)
        .card(cornerRadius: 12)
    }

    private var table: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Text("Time").frame(width: 64, alignment: .leading)
                Text("Actor").frame(width: 120, alignment: .leading)
                Text("Event").frame(width: 150, alignment: .leading)
                Text("Target · detail").frame(maxWidth: .infinity, alignment: .leading)
                Text("Hash").frame(width: 56, alignment: .leading)
            }
            .font(SF.font(11.5, .medium))
            .foregroundStyle(SF.muted)
            .padding(.horizontal, 16)
            .padding(.vertical, 9)
            ForEach(records) { r in
                Divider()
                Button {
                    selected = r.id
                } label: {
                    HStack(spacing: 12) {
                        Text(CPTime.clock(r.at)).font(SF.mono(11.5)).foregroundStyle(SF.muted).frame(width: 64, alignment: .leading)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(r.actor).font(SF.font(12.5)).lineLimit(1)
                            Text(r.actorKindLabel).font(SF.font(11.5)).foregroundStyle(SF.muted)
                        }
                        .frame(width: 120, alignment: .leading)
                        Text(r.event).font(SF.mono(12)).lineLimit(1).frame(width: 150, alignment: .leading)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(r.target).font(SF.font(12.5, .medium)).lineLimit(1)
                            Text(r.detail).font(SF.font(11.5)).foregroundStyle(SF.muted).lineLimit(1)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        Text(r.shortHash).font(SF.mono(11.5)).foregroundStyle(SF.muted).frame(width: 56, alignment: .leading)
                    }
                    .foregroundStyle(SF.ink)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 9)
                    .background(current?.id == r.id ? SF.fill : .clear)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .card(cornerRadius: 12)
    }

    @ViewBuilder private var investigate: some View {
        if let r = current {
            VStack(alignment: .leading, spacing: 0) {
                HStack {
                    Text("Investigate").font(SF.font(14, .semibold))
                    Spacer()
                    Text(r.event).font(SF.mono(11.5)).foregroundStyle(SF.muted)
                }
                .padding(.bottom, 6)
                ForEach(r.investigation, id: \.0) { row in
                    KVRow(label: row.0, value: row.1)
                }
                KVRow(label: "When", value: r.at.map { $0.formatted(date: .abbreviated, time: .standard) } ?? "")
                KVRow(label: "Record", value: "#\(r.seq) · \(r.shortHash) ← prev \(r.shortPrev)", mono: true)
            }
            .padding(18)
            .card(cornerRadius: 12)
        }
    }

    private func export(_ format: String) {
        exporting = true
        Task {
            if let data = await control.export(format: format) {
                let stamp = Date().formatted(.iso8601.year().month().day())
                do {
                    let url = try SaveFile.save(data, suggested: "sidefleet-audit-\(stamp).\(format)")
                    control.exported(data, format: format, to: url?.lastPathComponent)
                } catch {
                    control.exported(data, format: format, to: nil, error: error)
                }
            }
            exporting = false
        }
    }
}
