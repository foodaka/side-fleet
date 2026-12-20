import Foundation
import Observation
import XCTest
@testable import SidefleetKit

/// A thread follows its newest line until you scroll up, and a bottom that wobbles while rows are
/// measured doesn't flip it.
final class BottomPinTests: XCTestCase {
    func testStartsPinned() {
        XCTAssertTrue(BottomPin().pinned)
    }

    func testScrollingUpUnpinsAndComingBackPins() {
        let pin = BottomPin()
        pin.setViewport(600)
        pin.bottomMoved(to: 600 + 400)
        XCTAssertFalse(pin.pinned)
        pin.bottomMoved(to: 600 + 30)
        XCTAssertTrue(pin.pinned)
    }

    func testAWobbleNearTheBottomDoesNotFlip() {
        let pin = BottomPin()
        pin.setViewport(600)
        // A lazy stack measuring rows moves the bottom back and forth by a few points.
        for y: CGFloat in [640, 660, 700, 655, 720, 649, 690] {
            pin.bottomMoved(to: y)
            XCTAssertTrue(pin.pinned, "pinned at y=\(y)")
        }

        pin.bottomMoved(to: 1000)
        XCTAssertFalse(pin.pinned)
        for y: CGFloat in [700, 680, 720, 660, 700] {
            pin.bottomMoved(to: y)
            XCTAssertFalse(pin.pinned, "unpinned at y=\(y)")
        }
    }

    func testDroppedBottomUnpinsAndPinBringsItBack() {
        let pin = BottomPin()
        pin.bottomDropped()
        XCTAssertFalse(pin.pinned)
        pin.pin()
        XCTAssertTrue(pin.pinned)
    }

    func testOnlyRealChangesAreObserved() {
        let pin = BottomPin()
        pin.setViewport(600)
        let changes = Counter()
        withObservationTracking { _ = pin.pinned } onChange: { changes.add() }
        pin.setViewport(500)
        pin.bottomMoved(to: 520)
        pin.bottomMoved(to: 540)
        pin.pin()
        XCTAssertEqual(changes.value, 0, "the visible height and staying pinned change nothing a view reads")
        pin.bottomMoved(to: 2000)
        XCTAssertEqual(changes.value, 1)
    }
}

private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var n = 0
    var value: Int { lock.withLock { n } }
    func add() { lock.withLock { n += 1 } }
}
