import SidefleetKit
import SwiftUI

/// Who is in the org, and a link to bring in more.
struct TeamScreen: View {
    @Environment(Stores.self) private var stores
    @State private var removing: Member?
    @State private var pasted = ""

    private var fleet: FleetStore { stores.fleet }

    var body: some View {
        @Bindable var team = stores.team
        List {
            Section("\(fleet.org?.name ?? "Org")") {
                ForEach(fleet.members) { m in
                    HStack(spacing: 12) {
                        Avatar(login: m.login, size: 34)
                        VStack(alignment: .leading, spacing: 1) {
                            Text("@\(m.login)" + (m.id == fleet.userID ? " (you)" : ""))
                            Text([m.role == "owner" ? "Owner" : "Member", team.machines(of: m.id) > 0 ? Format.plural(team.machines(of: m.id), "machine") : nil].compactMap { $0 }.joined(separator: ", ")).font(.footnote).foregroundStyle(SF.muted)
                        }
                    }
                    .swipeActions {
                        if m.id == fleet.userID ? team.canLeave(m) : fleet.isOwner { Button(m.id == fleet.userID ? "Leave" : "Remove", role: .destructive) { removing = m } }
                    }
                }
            }
            if fleet.isOwner, !team.personal {
                Section {
                    Picker("Works for", selection: $team.expiresDays) { ForEach([1, 7, 30], id: \.self) { Text(Format.plural($0, "day")).tag($0) } }
                    Toggle("One person only", isOn: $team.onePerson).tint(SF.ok)
                    if let code = team.fresh, let url = URL(string: TeamStore.link(code: code, control: stores.controlURL)) {
                        ShareLink(item: url) { Label("Share the link", systemImage: "square.and.arrow.up").foregroundStyle(SF.ink) }
                        Button("Make another", systemImage: "link") { team.forgetLink() }.foregroundStyle(SF.ink)
                    } else {
                        Button(team.creating ? "Making it…" : "Make an invite link", systemImage: "link") { Task { await team.createInvite() } }.disabled(team.creating).foregroundStyle(SF.ink)
                    }
                } header: { Text("Invite people") } footer: {
                    Text(team.fresh != nil ? "It’s shown once. Anyone with the link can join until it runs out." : "They join as members, sign in with GitHub, and connect machines of their own.")
                }
                if !team.pending.isEmpty {
                    Section("Links that still work") {
                        ForEach(team.pending) { i in
                            HStack {
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(i.maxUses == 1 ? "For one person" : "Used \(Format.plural(i.uses, "time"))")
                                    Text("Runs out \(Format.until(i.expiresAt, now: fleet.now))").font(.footnote).foregroundStyle(SF.muted)
                                }
                                Spacer()
                                Button("Revoke") { Task { await team.revoke(i) } }.font(.subheadline).foregroundStyle(SF.errInk).buttonStyle(.borderless)
                            }
                        }
                    }
                }
            }
            Section {
                HStack {
                    TextField("Invite link", text: $pasted).textInputAutocapitalization(.never).autocorrectionDisabled().keyboardType(.URL)
                    Button("Open") {
                        if let c = TeamStore.code(from: pasted) { stores.joining = JoinCode(code: c) }
                        pasted = ""
                    }
                    .disabled(TeamStore.code(from: pasted) == nil)
                }
            } header: { Text("Got a link?") }
        }
        .ground()
        .navigationTitle("Team")
        .navigationBarTitleDisplayMode(.inline)
        .task { await team.load() }
        // The link just made has the old choices: sharing it as the new ones could let in more than one person.
        .onChange(of: team.expiresDays) { _, _ in team.forgetLink() }
        .onChange(of: team.onePerson) { _, _ in team.forgetLink() }
        .refreshable { await team.load() }
        .confirmationDialog(removing.map { $0.id == fleet.userID ? "Leave \(fleet.org?.name ?? "this org")?" : "Remove @\($0.login)?" } ?? "", isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }), titleVisibility: .visible, presenting: removing) { m in
            Button(m.id == fleet.userID ? "Leave" : "Remove", role: .destructive) {
                Task { if await team.remove(m) { stores.switchOrg("") } }
            }
        }
    }
}

/// An invite link: who invited you where, and joining.
struct JoinSheet: View {
    var code: String
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var model: JoinModel?

    var body: some View {
        VStack(spacing: 18) {
            Image(systemName: "person.2.badge.plus").font(.largeTitle).foregroundStyle(SF.muted)
            if let info = model?.info {
                if info.valid {
                    Text("Join \(info.orgName)").font(.title2.weight(.semibold))
                    Text(model?.already == true ? "You’re in it already." : "\(info.inviterLogin.map { "@\($0)" } ?? "Someone") invited you. You’ll see the team’s tasks and machines; yours keep running only your own tasks.").foregroundStyle(SF.muted).multilineTextAlignment(.center)
                    Button(model?.joining == true ? "Joining…" : "Join") {
                        Task {
                            guard let org = await model?.join() else { return }
                            Haptics.success()
                            dismiss()
                            stores.switchOrg(org.id)
                        }
                    }
                    .buttonStyle(PrimaryButtonStyle(wide: true)).disabled(model?.joining == true)
                } else {
                    Text(info.problem).font(.headline).multilineTextAlignment(.center)
                }
            } else if model?.failed == true {
                Text("Couldn’t look the invite up").font(.headline)
                Button("Try again") { Task { await model?.load() } }.buttonStyle(SecondaryButtonStyle())
            } else {
                ProgressView()
            }
            Button("Not now") { dismiss() }.foregroundStyle(SF.muted).frame(minHeight: SF.touch)
        }
        .padding(28)
        .presentationDetents([.medium])
        .task {
            let m = JoinModel(code: code, fleet: stores.fleet)
            model = m
            await m.load()
        }
    }
}
