#if os(iOS)
import SwiftUI
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactGroupedLists

/// A custom grouped row beside hand-built list cells (LLP 1084 §2). One whose author says nothing keeps the room above
/// and below its content and the minimum height of a `UIHostingConfiguration` cell, which are a SwiftUI `List` row's;
/// one whose author writes no padding and no minimum is a view pinned to its cell's layout margins guide. `short` is
/// compared at the default size only: UIKit's minimum follows the text size (59 pt at `.accessibilityLarge`) and
/// Exact's is 52 pt at every size. `line` compares the room around its text, since a line of Exact's text is not as
/// tall as SwiftUI's at every size.
/// UIKit, so a simulator runs it: bun host/apple/build.mjs --test --ios
final class GroupedRowMarginsIOSTests: XCTestCase {
    private enum Row: String, CaseIterable {
        case unsaid, beside, line, short, flush
    }

    func testACustomRowKeepsTheRoomOfAHandBuiltCell() throws {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene else {
            throw missing("scene", "native list cells need a window scene")
        }
        let path = try XCTUnwrap(ProcessInfo.processInfo.environment["EXACT_GROUPED_ROW_MARGINS_PLAN"])
        let plan = try Data(contentsOf: URL(fileURLWithPath: path))
        ExactGroupedLists.install()
        let session = ExactApp.shared.makeSession(label: "grouped-row-margins")
        let view = ExactView(session: session), root = UIViewController()
        let window = UIWindow(windowScene: scene)
        let previousPin = PageFacts.pinnedRootFontSize
        defer {
            session.destroy()
            PageFacts.pinnedRootFontSize = previousPin
        }
        window.frame = scene.coordinateSpace.bounds
        window.rootViewController = root
        window.makeKeyAndVisible()
        view.frame = root.view.bounds
        root.view.addSubview(view)
        XCTAssertNil(session.boot(plan: plan, size: view.bounds.size).error)
        let presenter = session.presenter, agent = Agent(session: session)
        func settle() {
            window.layoutIfNeeded()
            let reply = agent.clock(["settle": true])
            XCTAssertEqual(reply["settled"] as? Bool, true, "\(reply)")
            window.layoutIfNeeded()
        }
        func node(_ name: String) throws -> NodeView {
            try XCTUnwrap(presenter.views.values.first { $0.props["testId"] == name }, name)
        }
        let host = try XCTUnwrap(presenter.groupedLists as? GroupedListHost)

        for (size, category) in [("large", UIContentSizeCategory.large), ("accessibilityLarge", .accessibilityLarge)] {
            window.traitOverrides.preferredContentSizeCategory = category
            window.layoutIfNeeded()
            let traits = UITraitCollection(preferredContentSizeCategory: category)
            PageFacts.pinnedRootFontSize = Double(UIFont.preferredFont(forTextStyle: .body, compatibleWith: traits).pointSize)
            session.apply(session.runtime.setRootFontSize(PageFacts.rootFontSize))
            settle()

            for (style, appearance) in [("inset-grouped", UICollectionLayoutListConfiguration.Appearance.insetGrouped),
                                        ("grouped", .grouped), ("plain", .plain)] {
                let context = "\(style) \(size)"
                let picker = try node(style)
                XCTAssertNil(agent.tap(["id": Int(picker.id)])["error"], context)
                settle()
                let list = try XCTUnwrap(host.lists.values.first { $0.model.style == style }, context)
                list.collection.layoutIfNeeded()

                let boxProbe = UIView(), textProbe = UIView()
                let reference = UICollectionView(frame: list.collection.convert(list.collection.bounds, to: root.view),
                    collectionViewLayout: UICollectionViewCompositionalLayout.list(using: .init(appearance: appearance)))
                root.view.insertSubview(reference, belowSubview: view)
                let source = referenceRows(in: reference, boxProbe: boxProbe, textProbe: textProbe)
                window.layoutIfNeeded()
                reference.layoutIfNeeded()
                XCTAssertEqual(list.collection.traitCollection.preferredContentSizeCategory, category, context)
                XCTAssertEqual(reference.traitCollection.preferredContentSizeCategory, category, context)

                for row in Row.allCases {
                    let name = "\(context) \(row.rawValue)"
                    let exactRow = try node(row.rawValue)
                    let exact = try XCTUnwrap(list.cell(exactRow.id), name)
                    let index = try XCTUnwrap(source.indexPath(for: row), name)
                    let native = try XCTUnwrap(reference.cellForItem(at: index), name)
                    let (exactHeight, nativeHeight) = (exact.bounds.height, native.bounds.height)
                    let heights = "\(name) row height \(pair(exactHeight, nativeHeight))"
                    XCTAssertTrue(exactRow.isDescendant(of: exact.contentView), name)
                    if row != .line && (row != .short || category == .large) {
                        XCTAssertEqual(exactHeight, nativeHeight, accuracy: 0.5, heights)
                    }
                    if row == .unsaid || row == .line {
                        let content = try node(row == .line ? "line-text" : "unsaid-box")
                        let probe = row == .line ? textProbe : boxProbe
                        XCTAssertTrue(content.isDescendant(of: exactRow), name)
                        XCTAssertTrue(probe.isDescendant(of: native.contentView), name)
                        let exactContent = content.convert(content.bounds, to: exact)
                        let nativeContent = probe.convert(probe.bounds, to: native)
                        let message = "\(heights), content height \(pair(exactContent.height, nativeContent.height))"
                        XCTAssertEqual(exactContent.minY, nativeContent.minY, accuracy: 0.5, "\(message), space above")
                        XCTAssertEqual(exactHeight - exactContent.maxY, nativeHeight - nativeContent.maxY,
                                       accuracy: 0.5, "\(message), space below")
                        // Within a point, so the text is at this size on both sides
                        XCTAssertEqual(exactContent.height, nativeContent.height, accuracy: 1, "\(message), content height")
                    }
                }
                reference.removeFromSuperview()
            }
        }
    }

    private func referenceRows(in collection: UICollectionView, boxProbe: UIView, textProbe: UIView)
        -> UICollectionViewDiffableDataSource<Int, Row> {
        let registration = UICollectionView.CellRegistration<UICollectionViewListCell, Row> { cell, _, row in
            switch row {
            case .unsaid:
                cell.contentConfiguration = UIHostingConfiguration {
                    Color.clear.frame(height: 40).background(ContentProbe(view: boxProbe))
                }
            case .beside:
                cell.contentConfiguration = UIHostingConfiguration { Color.clear.frame(width: 40, height: 40) }
            case .line:
                cell.contentConfiguration = UIHostingConfiguration {
                    Text("One line").background(ContentProbe(view: textProbe))
                }
            case .short:
                cell.contentConfiguration = UIHostingConfiguration { Color.clear.frame(height: 10) }
            case .flush:
                let box = UIView()
                box.translatesAutoresizingMaskIntoConstraints = false
                cell.contentView.addSubview(box)
                let guide = cell.contentView.layoutMarginsGuide
                NSLayoutConstraint.activate([
                    box.leadingAnchor.constraint(equalTo: guide.leadingAnchor), box.trailingAnchor.constraint(equalTo: guide.trailingAnchor),
                    box.topAnchor.constraint(equalTo: guide.topAnchor), box.bottomAnchor.constraint(equalTo: guide.bottomAnchor),
                    box.heightAnchor.constraint(equalToConstant: 40),
                ])
            }
        }
        let source = UICollectionViewDiffableDataSource<Int, Row>(collectionView: collection) { collection, path, row in
            collection.dequeueConfiguredReusableCell(using: registration, for: path, item: row)
        }
        var snapshot = NSDiffableDataSourceSnapshot<Int, Row>()
        snapshot.appendSections([0])
        snapshot.appendItems(Row.allCases)
        source.applySnapshotUsingReloadData(snapshot)
        return source
    }

    private func pair(_ exact: CGFloat, _ native: CGFloat) -> String {
        String(format: "%.2f Exact, %.2f UIKit", exact, native)
    }

    private struct ContentProbe: UIViewRepresentable {
        let view: UIView

        func makeUIView(context: Context) -> UIView { view }
        func updateUIView(_ uiView: UIView, context: Context) {}
    }
}
#endif
