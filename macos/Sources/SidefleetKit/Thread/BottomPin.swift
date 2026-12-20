import Foundation
import Observation

/// Whether a thread is following its newest line, worked out from where the bottom of the thread
/// sits relative to the visible height.
///
/// It lives outside the thread's view so that scrolling only redraws what reads `pinned` (the
/// "latest message" button), not every turn. Pinning and unpinning use different distances so a
/// bottom that wobbles by a few points while rows are measured can't flip it back and forth.
@Observable
public final class BottomPin {
    /// Within this many points of the bottom counts as at the bottom.
    public static let pinWithin: CGFloat = 48
    /// Further than this from the bottom counts as scrolled up to read.
    public static let unpinBeyond: CGFloat = 160

    public private(set) var pinned = true
    @ObservationIgnored public private(set) var viewport: CGFloat = 0

    public init() {}

    /// The height of the visible part of the thread.
    public func setViewport(_ height: CGFloat) {
        viewport = height
    }

    /// The bottom of the thread moved to `y`, in the scroll view's own coordinates.
    public func bottomMoved(to y: CGFloat) {
        let below = y - viewport
        if pinned, below > Self.unpinBeyond {
            pinned = false
        } else if !pinned, below <= Self.pinWithin {
            pinned = true
        }
    }

    /// The bottom of the thread scrolled so far out of view that the lazy stack dropped it.
    public func bottomDropped() {
        if pinned { pinned = false }
    }

    /// The reader asked to follow the newest line again, or a new thread opened.
    public func pin() {
        if !pinned { pinned = true }
    }
}
