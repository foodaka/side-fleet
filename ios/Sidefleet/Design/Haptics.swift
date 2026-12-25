import UIKit

/// Small taps back from the phone, for things that happened because you asked: sent, approved,
/// denied, archived. Never for something that arrives by itself.
@MainActor
enum Haptics {
    static func success() { UINotificationFeedbackGenerator().notificationOccurred(.success) }
    static func warning() { UINotificationFeedbackGenerator().notificationOccurred(.warning) }
    static func error() { UINotificationFeedbackGenerator().notificationOccurred(.error) }
    static func tap() { UIImpactFeedbackGenerator(style: .light).impactOccurred() }
    static func select() { UISelectionFeedbackGenerator().selectionChanged() }
}

@MainActor
enum Clipboard {
    static func copy(_ text: String) {
        UIPasteboard.general.string = text
        Haptics.tap()
    }
}
