#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactGroupedLists

/// A grouped list keeps where the reader left it through its scene's stay in the background, where UIKit lays the
/// screen out at other widths for the system's snapshots. No test can send its app to the background, so these tell
/// the list the scene's moves and size it between them as UIKit does.
/// UIKit, so a simulator runs it: bun host/apple/build.mjs --test --ios
final class GroupedReadingIOSTests: XCTestCase {
    private var window: UIWindow?
    private var sources: [AnyObject] = []

    override func tearDown() { window?.isHidden = true; window = nil; super.tearDown() }

    func testAListAtItsEndComesBackAtItsEnd() throws {
        let collection = list()
        collection.contentInset.bottom = 300 // the keys up
        settle(collection) { self.end(collection) }
        collection.sceneChanged(UIScene.willDeactivateNotification)
        collection.sceneChanged(UIScene.didEnterBackgroundNotification)
        snapshotWidths(collection)
        collection.contentInset.bottom = 0 // and down on the return
        collection.layoutIfNeeded()
        collection.sceneChanged(UIScene.willEnterForegroundNotification)
        XCTAssertEqual(collection.contentOffset.y, end(collection), accuracy: 0.5, "at its end as the scene enters the foreground")
        collection.sceneChanged(UIScene.didActivateNotification)
        XCTAssertEqual(collection.contentOffset.y, end(collection), accuracy: 0.5, "and as it is active")
    }

    func testAListInItsMiddleComesBackAtItsRow() throws {
        let collection = list()
        settle(collection) { 900 }
        let row = try XCTUnwrap(collection.indexPathsForVisibleItems.compactMap { collection.layoutAttributesForItem(at: $0) }
            .filter { $0.frame.maxY > collection.contentOffset.y + collection.adjustedContentInset.top }.min { $0.frame.minY < $1.frame.minY })
        let below = row.frame.minY - collection.contentOffset.y
        collection.sceneChanged(UIScene.willDeactivateNotification)
        collection.sceneChanged(UIScene.didEnterBackgroundNotification)
        snapshotWidths(collection)
        collection.sceneChanged(UIScene.willEnterForegroundNotification)
        collection.sceneChanged(UIScene.didActivateNotification)
        let back = try XCTUnwrap(collection.layoutAttributesForItem(at: row.indexPath)).frame.minY - collection.contentOffset.y
        XCTAssertEqual(back, below, accuracy: 0.5, "its first row in view where it was")
    }

    func testADeactivationWithNoBackgroundMovesNothing() throws {
        let collection = list()
        settle(collection) { 600 }
        collection.sceneChanged(UIScene.willDeactivateNotification)
        collection.contentOffset.y = 200 // a move the reading does not undo
        collection.sceneChanged(UIScene.didActivateNotification)
        XCTAssertEqual(collection.contentOffset.y, 200)
    }

    /// A list of rows whose text wraps at the snapshots' widths, so each width measures them anew.
    private func list() -> GroupedCollectionView {
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 700, height: 500))
        let root = UIViewController()
        window.rootViewController = root
        window.makeKeyAndVisible()
        self.window = window
        let collection = GroupedCollectionView(frame: root.view.bounds, collectionViewLayout: UICollectionViewCompositionalLayout.list(using: .init(appearance: .insetGrouped)))
        let cell = UICollectionView.CellRegistration<UICollectionViewListCell, Int> { cell, _, item in
            var content = cell.defaultContentConfiguration()
            content.text = "Row \(item) " + String(repeating: "word ", count: item % 7 * 6)
            cell.contentConfiguration = content
        }
        let source = UICollectionViewDiffableDataSource<Int, Int>(collectionView: collection) { view, path, item in
            view.dequeueConfiguredReusableCell(using: cell, for: path, item: item)
        }
        sources.append(source)
        root.view.addSubview(collection)
        var snapshot = NSDiffableDataSourceSnapshot<Int, Int>()
        snapshot.appendSections([0, 1])
        snapshot.appendItems(Array(0..<30), toSection: 0)
        snapshot.appendItems(Array(30..<36), toSection: 1)
        source.applySnapshotUsingReloadData(snapshot)
        collection.layoutIfNeeded()
        return collection
    }

    private func end(_ c: UICollectionView) -> CGFloat { c.contentSize.height + c.adjustedContentInset.bottom - c.bounds.height }

    /// The offset `at` gives, placed until the self-sizing cells it shows hold still.
    private func settle(_ c: UICollectionView, at: () -> CGFloat) {
        for _ in 0..<5 {
            c.contentOffset.y = at()
            c.layoutIfNeeded()
        }
    }

    /// The widths UIKit lays the list out at for the system's snapshots, then its own again.
    private func snapshotWidths(_ c: UICollectionView) {
        let width = c.frame.width
        for w in [420, 330, 420, width] {
            c.frame.size.width = w
            c.layoutIfNeeded()
        }
    }
}
#endif
