import SidefleetKit
import SwiftUI
import UIKit

// Sidefleet's tokens (web/src/routes/layout.css), as the Mac app has them. A warm grey ground, near-black
// ink, white surfaces. Status colours carry meaning only: running = violet, queued = amber,
// succeeded = green, failed = red.

extension UIColor {
    convenience init(rgb: UInt32) {
        self.init(red: CGFloat((rgb >> 16) & 0xff) / 255, green: CGFloat((rgb >> 8) & 0xff) / 255, blue: CGFloat(rgb & 0xff) / 255, alpha: 1)
    }
}

extension Color {
    init(rgb: UInt32) { self.init(uiColor: UIColor(rgb: rgb)) }

    /// Follows light and dark, and steps up to `strong` when Increase Contrast is on.
    static func adaptive(_ light: UInt32, _ dark: UInt32, strong: (UInt32, UInt32)? = nil) -> Color {
        Color(uiColor: UIColor { t in
            let isDark = t.userInterfaceStyle == .dark
            if let strong, t.accessibilityContrast == .high { return UIColor(rgb: isDark ? strong.1 : strong.0) }
            return UIColor(rgb: isDark ? dark : light)
        })
    }
}

/// `amount` of `a` over `b`, as the page's line tints mix into the card.
private func mix(_ a: UInt32, _ amount: Double, into b: UInt32) -> UInt32 {
    func channel(_ shift: UInt32) -> UInt32 {
        let x = Double((a >> shift) & 0xff), y = Double((b >> shift) & 0xff)
        return UInt32((x * amount + y * (1 - amount)).rounded()) << shift
    }
    return channel(16) | channel(8) | channel(0)
}

enum SF {
    static let background = Color.adaptive(0xf7f7f5, 0x161615)
    static let card = Color.adaptive(0xffffff, 0x1f1f1d)
    static let ink = Color.adaptive(0x191919, 0xececE8, strong: (0x000000, 0xffffff))
    static let inkInverse = Color.adaptive(0xffffff, 0x161615)
    static let muted = Color.adaptive(0x6b6a65, 0xa09f99, strong: (0x45443f, 0xc9c8c1))
    static let faint = Color.adaptive(0x8f8e88, 0x7c7b75, strong: (0x5f5e58, 0xa9a8a1))
    static let border = Color.adaptive(0xe6e6e2, 0x2e2e2b, strong: (0xb9b8b1, 0x5b5a55))
    static let input = Color.adaptive(0xdeded9, 0x383833)
    static let fill = Color.adaptive(0xefefeb, 0x282826)
    static let pressed = Color.adaptive(0xe7e7e2, 0x2e2e2b)
    static let code = Color.adaptive(0xf3f3f0, 0x1a1a18)

    static let run = Color.adaptive(0x8b5cf6, 0xa78bfa)
    static let runSoft = Color.adaptive(0xf1eafb, 0x2a2238)
    static let runInk = Color.adaptive(0x5b3aa8, 0xc9b5fb)
    static let queue = Color.adaptive(0xf08a2e, 0xf5a25a)
    static let queueSoft = Color.adaptive(0xfdf1e6, 0x33261a)
    static let queueInk = Color.adaptive(0x94470a, 0xf7c08a)
    static let ok = Color.adaptive(0x13a05a, 0x3ccf86)
    static let okSoft = Color.adaptive(0xe6f6ee, 0x17291f)
    static let okInk = Color.adaptive(0x0b6b3a, 0x7fe0ae)
    static let err = Color.adaptive(0xe5484d, 0xf2555a)
    static let errSoft = Color.adaptive(0xfdecec, 0x331b1c)
    static let errInk = Color.adaptive(0xa32323, 0xf8a0a3)
    static let off = Color.adaptive(0xb4b2a9, 0x5b5a55)
    static let merged = Color.adaptive(0x7c3aed, 0xb794f6)
    static let mergedSoft = Color.adaptive(0xf1eafb, 0x2a2238)

    // Diffs: green for what was added, red for what was removed. Line tints mix into the card.
    private static let addL: UInt32 = 0x2da44e, addD: UInt32 = 0x3fb950, delL: UInt32 = 0xe5484d, delD: UInt32 = 0xf85149
    private static let cardL: UInt32 = 0xffffff, cardD: UInt32 = 0x1f1f1d
    static let diffAdd = Color.adaptive(addL, addD)
    static let diffDel = Color.adaptive(delL, delD)
    static let diffAddInk = Color.adaptive(0x1a7f37, 0x6fdd8b)
    static let diffDelInk = Color.adaptive(0xc4262e, 0xff9b95)
    static let diffAddLine = Color.adaptive(mix(addL, 0.10, into: cardL), mix(addD, 0.13, into: cardD))
    static let diffAddNum = Color.adaptive(mix(addL, 0.18, into: cardL), mix(addD, 0.22, into: cardD))
    static let diffAddWord = Color.adaptive(mix(addL, 0.30, into: cardL), mix(addD, 0.36, into: cardD))
    static let diffDelLine = Color.adaptive(mix(delL, 0.09, into: cardL), mix(delD, 0.13, into: cardD))
    static let diffDelNum = Color.adaptive(mix(delL, 0.16, into: cardL), mix(delD, 0.22, into: cardD))
    static let diffDelWord = Color.adaptive(mix(delL, 0.27, into: cardL), mix(delD, 0.36, into: cardD))
    static let diffHunk = Color.adaptive(mix(0x191919, 0.035, into: cardL), mix(0xececE8, 0.04, into: cardD))

    // GitHub's syntax colours, as the page's Shiki themes use them.
    static let synKeyword = Color.adaptive(0xcf222e, 0xff7b72)
    static let synString = Color.adaptive(0x0a3069, 0xa5d6ff)
    static let synComment = Color.adaptive(0x6e7781, 0x8b949e)
    static let synNumber = Color.adaptive(0x0550ae, 0x79c0ff)
    static let synType = Color.adaptive(0x953800, 0xffa657)
    static let synFunction = Color.adaptive(0x8250df, 0xd2a8ff)

    /// Screen edges to content.
    static let margin: CGFloat = 16
    /// The smallest thing a finger should have to hit.
    static let touch: CGFloat = 44
}

extension Font {
    /// SF Mono at a text style's size, so code grows with Dynamic Type like everything else.
    static func mono(_ style: Font.TextStyle, _ weight: Font.Weight = .regular) -> Font { .system(style, design: .monospaced, weight: weight) }
}

extension TokenKind {
    var color: Color {
        switch self {
        case .plain: SF.ink
        case .keyword: SF.synKeyword
        case .string: SF.synString
        case .comment: SF.synComment
        case .number: SF.synNumber
        case .type: SF.synType
        case .function: SF.synFunction
        }
    }
}

extension Appearance {
    var colorScheme: ColorScheme? {
        switch self {
        case .system: nil
        case .light: .light
        case .dark: .dark
        }
    }
}

extension InboxItem {
    /// Colour of its marker.
    var toneColor: Color {
        switch InboxStore.tone(reason) {
        case .ok: SF.ok
        case .queue: SF.queue
        case .run: SF.queue
        case .err: SF.err
        }
    }

    /// Words in the colour of its reason.
    var toneInk: Color {
        switch InboxStore.inkTone(reason) {
        case .ok: SF.okInk
        case .queue: SF.queueInk
        case .run: SF.runInk
        case .err: SF.errInk
        }
    }
}
