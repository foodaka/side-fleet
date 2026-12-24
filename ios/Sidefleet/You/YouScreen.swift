import SidefleetKit
import SwiftUI

/// Who you are here, which org you're acting in, and everything that isn't a task or a machine.
struct YouScreen: View {
    @Environment(Stores.self) private var stores
    @State private var leaving = false
    @State private var feedback = false

    private var fleet: FleetStore { stores.fleet }
    private var orgs: [Org] { fleet.me?.orgs ?? [] }

    var body: some View {
        List {
            Section {
                HStack(spacing: 14) {
                    Avatar(login: fleet.me?.user?.login ?? "key", size: 46)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(fleet.me?.user.map { "@\($0.login)" } ?? "Developer key").font(.headline)
                        Text(stores.isDemo ? "Made-up data" : stores.controlURL?.host() ?? "").font(.footnote).foregroundStyle(SF.muted)
                    }
                }
                .padding(.vertical, 4)
                if orgs.count > 1 {
                    Picker("Org", selection: Binding(get: { fleet.org?.id ?? "" }, set: { stores.switchOrg($0) })) { ForEach(orgs) { Text($0.name).tag($0.id) } }
                }
            }
            Section {
                link("Usage", "chart.bar", .usage)
                link("Rooms", "shippingbox", .rooms)
                if fleet.me?.user != nil { link("Team", "person.2", .team, fleet.members.count > 1 ? "\(fleet.members.count)" : nil) }
                link("Settings", "gearshape", .settings)
            }
            Section {
                Button { feedback = true } label: { Label("Send feedback", systemImage: "envelope").foregroundStyle(SF.ink) }
                Button(role: .destructive) { leaving = true } label: { Label(stores.isDemo ? "Leave the demo" : "Sign out", systemImage: "rectangle.portrait.and.arrow.right").foregroundStyle(SF.errInk) }
                    .accessibilityIdentifier("sign-out")
            } footer: {
                Text("Sidefleet for iPhone \(Self.version)" + (fleet.setup.map { " · control plane \($0.version)" } ?? "")).frame(maxWidth: .infinity).padding(.top, 14)
            }
        }
        .ground()
        .navigationTitle("You")
        .sheet(isPresented: $feedback) { FeedbackSheet() }
        .confirmationDialog(stores.isDemo ? "Leave the demo?" : "Sign out of \(stores.controlURL?.host() ?? "Sidefleet")?", isPresented: $leaving, titleVisibility: .visible) {
            Button(stores.isDemo ? "Leave" : "Sign out", role: .destructive) { stores.onSignOut?() }
        } message: {
            if !stores.isDemo { Text("Your tasks keep running. This phone forgets the sign-in, its copy of the list and unsent drafts.") }
        }
    }

    static var version: String { Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "" }

    private func link(_ title: String, _ symbol: String, _ dest: Dest, _ value: String? = nil) -> some View {
        NavigationLink(value: dest) {
            HStack {
                Label(title, systemImage: symbol).foregroundStyle(SF.ink)
                Spacer()
                if let value { Text(value).foregroundStyle(SF.muted).monospacedDigit() }
            }
        }
        .accessibilityIdentifier("you-\(title.lowercased())")
    }
}

private struct FeedbackSheet: View {
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var message = ""
    @State private var email = ""
    @State private var sending = false
    @State private var error: String?
    @FocusState private var focused: Bool

    private func send() {
        sending = true
        Task {
            do {
                try await Feedback.send(message: message, email: email, build: "ios \(YouScreen.version)")
                Haptics.success()
                stores.toasts.show("Thank you", detail: "It goes straight to the people who make Sidefleet.")
                dismiss()
            } catch { self.error = error.localizedDescription }
            sending = false
        }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("What’s working, what isn’t, what’s missing", text: $message, axis: .vertical).lineLimit(5...12).focused($focused)
                    TextField("Email, if you’d like an answer", text: $email).keyboardType(.emailAddress).textContentType(.emailAddress).textInputAutocapitalization(.never).autocorrectionDisabled()
                } footer: {
                    if let error { Text(error).foregroundStyle(SF.errInk) } else { Text("Sent to sidefleet.xyz with this app’s version, and nothing about your tasks or machines.") }
                }
            }
            .ground()
            .navigationTitle("Feedback")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) { Button(sending ? "Sending…" : "Send", action: send).disabled(sending || stores.isDemo || message.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty) }
            }
        }
        .onAppear { focused = true }
    }
}
