import SidefleetKit
import SwiftUI

/// The buttons for a held tool call, the same in a task's thread and on Approvals.
struct ApprovalChoiceButtons: View {
    var choices: [ApprovalChoice]
    var held: Bool
    /// The choice being carried out, if any.
    var busy: ApprovalChoice?
    var height: CGFloat = 34
    var choose: (ApprovalChoice) -> Void

    var body: some View {
        ForEach(choices, id: \.self) { c in
            Group {
                switch c {
                case .approve:
                    Button { choose(c) } label: {
                        Label(busy == c ? c.busyTitle : c.title(held: held), systemImage: "checkmark").frame(minWidth: 72)
                    }
                    .buttonStyle(PrimaryButtonStyle(height: height))
                case .always(let scope):
                    Button { choose(c) } label: { Text(busy == c ? c.busyTitle : c.title(held: held)) }
                        .buttonStyle(SecondaryButtonStyle(height: height))
                        .help("Approve now and stop asking about exactly this command \(scope == .repo ? "in this repo" : "for this agent")")
                case .deny:
                    Button { choose(c) } label: {
                        Label(busy == c ? c.busyTitle : c.title(held: held), systemImage: "xmark").frame(minWidth: 72)
                    }
                    .buttonStyle(SecondaryButtonStyle(height: height))
                }
            }
            .disabled(busy != nil)
            .lineLimit(1)
            .fixedSize()
        }
    }
}
