import SidefleetKit
import SwiftUI

// Who owns an agent: claiming it, giving it to someone, and editing its details (owner
// included). An owner is a member, or a name typed in for someone without an account here.

/// A member, or "Someone without an account" and a name.
struct OwnerField: View {
    var label = "Owner"
    @Binding var value: String
    var members: [Member]
    @State private var other = false

    private static let otherTag = "__other__"

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(SF.font(11.5)).foregroundStyle(SF.muted)
            if !members.isEmpty {
                Picker(label, selection: Binding(
                    get: { members.contains { $0.id == value } ? value : other ? Self.otherTag : "" },
                    set: { v in
                        other = v == Self.otherTag
                        value = other ? "" : v
                    })) {
                    if value.isEmpty && !other { Text("Choose a member").tag("") }
                    ForEach(members) { m in Text(m.login).tag(m.id) }
                    Text("Someone without an account").tag(Self.otherTag)
                }
                .labelsHidden()
            }
            if members.isEmpty || other {
                TextField("Their name", text: $value)
                    .textFieldStyle(.roundedBorder)
                    .accessibilityLabel("\(label)'s name")
            }
        }
        .onAppear { other = !value.isEmpty && !members.contains { $0.id == value } }
    }
}

/// "Claim" (with the developer key, by name) or "Assign owner", from the banner.
struct OwnerSheet: View {
    enum Mode { case claim, assign }
    var agent: ControlAgent
    var mode: Mode
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var value = ""
    @State private var busy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(mode == .claim ? "Claim \(agent.name)" : "Assign an owner to \(agent.name)").font(SF.font(17, .semibold))
            Text(mode == .claim
                 ? "You're signed in with the developer key, which isn't a person. Say who you are, and its actions count as yours from here on."
                 : "Its actions count as theirs from here on. The change is recorded in the audit log.")
                .font(SF.font(13)).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true)
            if mode == .claim {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Your name").font(SF.font(11.5)).foregroundStyle(SF.muted)
                    TextField("Your name", text: $value).textFieldStyle(.roundedBorder)
                }
            } else {
                OwnerField(label: "New owner", value: $value, members: stores.fleet.members)
            }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.buttonStyle(SecondaryButtonStyle()).keyboardShortcut(.cancelAction)
                Button(busy ? "Saving…" : mode == .claim ? "Claim" : "Assign") {
                    busy = true
                    Task {
                        let name = value.trimmingCharacters(in: .whitespaces)
                        let ok = mode == .claim ? await stores.control.claim(agent.id, name: name) : await stores.control.assignOwner(agent.id, to: value)
                        busy = false
                        if ok { dismiss() }
                    }
                }
                .buttonStyle(PrimaryButtonStyle())
                .keyboardShortcut(.defaultAction)
                .disabled(busy || value.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .padding(22)
        .frame(width: 460)
        .onAppear { if mode == .claim { value = stores.control.lastOwnerName } }
    }
}

/// Identity & configuration's Edit: description, team, environment, risk, and (org owners) the owner.
struct EditAgentSheet: View {
    var agent: ControlAgent
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var edit: AgentEdit?
    @State private var busy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Edit \(agent.name)").font(SF.font(17, .semibold))
            if let binding = Binding($edit) {
                field("Description", binding.description)
                HStack(spacing: 10) {
                    field("Team", binding.team)
                    field("Environment", binding.environment)
                }
                if stores.fleet.isOwner {
                    OwnerField(value: binding.owner, members: stores.fleet.members)
                }
                VStack(alignment: .leading, spacing: 4) {
                    Text("Risk").font(SF.font(11.5)).foregroundStyle(SF.muted)
                    Picker("Risk", selection: binding.risk) {
                        Text("Unknown").tag("unknown")
                        Text("Low").tag("low")
                        Text("Medium").tag("medium")
                        Text("High").tag("high")
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                }
            }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.buttonStyle(SecondaryButtonStyle()).keyboardShortcut(.cancelAction)
                Button(busy ? "Saving…" : "Save") {
                    guard let edit else { return }
                    busy = true
                    Task {
                        let ok = await stores.control.update(agent.id, edit.changes(from: agent, members: stores.fleet.members, isOrgOwner: stores.fleet.isOwner))
                        busy = false
                        if ok { dismiss() }
                    }
                }
                .buttonStyle(PrimaryButtonStyle())
                .keyboardShortcut(.defaultAction)
                .disabled(busy)
            }
        }
        .padding(22)
        .frame(width: 500)
        .onAppear { if edit == nil { edit = AgentEdit(agent) } }
    }

    private func field(_ label: String, _ text: Binding<String>) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(SF.font(11.5)).foregroundStyle(SF.muted)
            TextField(label, text: text).textFieldStyle(.roundedBorder)
        }
    }
}
