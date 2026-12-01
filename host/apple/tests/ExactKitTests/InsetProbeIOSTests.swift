#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit

/// What UIKit itself does with a scroll view's indicators and a refresh control's room, measured on hand-built UIKit
/// screens (LLP 1123, §"Evidence: measured on expo/exact", "Scroll indicators, 2026-11-30" and "Refresh control's
/// room, 2026-11-30"). Each test reports its measurements as its failure, so it runs only when asked:
/// `TEST_RUNNER_EXACT_INSET_PROBE=1` in the environment of `bun host/apple/build.mjs --test --ios --only InsetProbeIOSTests`.
final class InsetProbeIOSTests: XCTestCase {
    override func setUpWithError() throws {
        guard ProcessInfo.processInfo.environment["EXACT_INSET_PROBE"] != nil else {
            throw XCTSkip("measures UIKit's indicators and refresh room; set EXACT_INSET_PROBE=1 to run it")
        }
    }

    private let strip = UIEdgeInsets(top: 0, left: 0, bottom: 0, right: 84)

    private func spin(_ seconds: Double = 0.15) { RunLoop.main.run(until: Date().addingTimeInterval(seconds)) }

    private func window(_ scene: UIWindowScene, _ root: UIViewController) -> UIWindow {
        let window = UIWindow(windowScene: scene)
        window.frame = scene.coordinateSpace.bounds
        window.rootViewController = root
        window.makeKeyAndVisible()
        window.layoutIfNeeded()
        spin()
        return window
    }

    /// The indicators as UIKit draws them, shown, in `space`'s coordinates.
    private func indicators(_ s: UIScrollView, in space: UIView) -> (vertical: CGRect?, horizontal: CGRect?) {
        s.flashScrollIndicators()
        s.superview?.layoutIfNeeded()
        let bars = s.subviews.filter { String(describing: type(of: $0)) == "_UIScrollViewScrollIndicator" }
        for bar in bars { bar.layer.removeAllAnimations(); bar.alpha = 1 }
        let frames = bars.map { space.convert($0.bounds, from: $0) }
        return (frames.first { $0.height > $0.width }, frames.first { $0.width > $0.height })
    }

    private func r(_ v: CGFloat) -> String { String(format: "%.1f", v) }
    private func e(_ i: UIEdgeInsets) -> String { "\(r(i.top)),\(r(i.left)),\(r(i.bottom)),\(r(i.right))" }

    func testVerticalIndicatorMapping() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "UIKit lays out bars and large titles in a window a scene holds") }
        var out: [String] = []
        let writes: [(String, UIEdgeInsets)] = [("0", .zero), ("t20", .init(top: 20, left: 0, bottom: 0, right: 0)),
            ("b20", .init(top: 0, left: 0, bottom: 20, right: 0)), ("t-10", .init(top: -10, left: 0, bottom: 0, right: 0)),
            ("l20", .init(top: 0, left: 20, bottom: 0, right: 0)), ("r20", .init(top: 0, left: 0, bottom: 0, right: 20)),
            ("r84", .init(top: 0, left: 0, bottom: 0, right: 84))]
        for title in ["large", "inline", "none"] {
            for automatic in [true, false] {
                for (name, written) in writes {
                    let table = UITableViewController(style: .plain)
                    table.tableView.register(UITableViewCell.self, forCellReuseIdentifier: "c")
                    let source = Rows(); table.tableView.dataSource = source
                    let root: UIViewController
                    if title == "none" { root = table } else {
                        let nav = UINavigationController(rootViewController: table)
                        nav.navigationBar.prefersLargeTitles = title == "large"
                        table.title = "Title"
                        table.navigationItem.largeTitleDisplayMode = title == "large" ? .always : .never
                        root = nav
                    }
                    root.additionalSafeAreaInsets = strip
                    let w = window(scene, root)
                    let tv = table.tableView!
                    tv.automaticallyAdjustsScrollIndicatorInsets = automatic
                    tv.verticalScrollIndicatorInsets = written
                    w.layoutIfNeeded(); spin()
                    let top = indicators(tv, in: w).vertical
                    tv.setContentOffset(CGPoint(x: 0, y: tv.contentSize.height - tv.bounds.height + tv.adjustedContentInset.bottom), animated: false)
                    w.layoutIfNeeded(); spin()
                    let end = indicators(tv, in: w).vertical
                    out.append("V \(title) auto=\(automatic) w=\(name) safe=\(e(tv.safeAreaInsets)) adj=\(e(tv.adjustedContentInset)) x=\(top.map { r($0.minX) } ?? "-") track=\(top.map { r($0.minY) } ?? "-")..\(end.map { r($0.maxY) } ?? "-")")
                    w.isHidden = true
                    _ = source
                }
            }
        }
        XCTFail("PROBE\n" + out.joined(separator: "\n"))
    }

    func testHorizontalIndicatorMapping() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "UIKit lays out safe areas in a window a scene holds") }
        var out: [String] = []
        let writes: [(String, UIEdgeInsets)] = [("0", .zero), ("b20", .init(top: 0, left: 0, bottom: 20, right: 0)),
            ("l20", .init(top: 0, left: 20, bottom: 0, right: 0)), ("r20", .init(top: 0, left: 0, bottom: 0, right: 20)),
            ("r84", .init(top: 0, left: 0, bottom: 0, right: 84)), ("t20", .init(top: 20, left: 0, bottom: 0, right: 0))]
        for behavior in [UIScrollView.ContentInsetAdjustmentBehavior.never, .always] {
            for automatic in [true, false] {
                for (name, written) in writes {
                    let root = UIViewController()
                    root.additionalSafeAreaInsets = strip
                    let w = window(scene, root)
                    let s = UIScrollView(frame: root.view.bounds)
                    s.contentInsetAdjustmentBehavior = behavior
                    s.contentSize = CGSize(width: root.view.bounds.width * 4, height: root.view.bounds.height * 4)
                    root.view.addSubview(s)
                    s.automaticallyAdjustsScrollIndicatorInsets = automatic
                    s.horizontalScrollIndicatorInsets = written
                    s.verticalScrollIndicatorInsets = written
                    w.layoutIfNeeded(); spin()
                    s.setContentOffset(CGPoint(x: -s.adjustedContentInset.left, y: -s.adjustedContentInset.top), animated: false)
                    w.layoutIfNeeded(); spin()
                    let start = indicators(s, in: w)
                    s.setContentOffset(CGPoint(x: s.contentSize.width - s.bounds.width + s.adjustedContentInset.right,
                                               y: s.contentSize.height - s.bounds.height + s.adjustedContentInset.bottom), animated: false)
                    w.layoutIfNeeded(); spin()
                    let end = indicators(s, in: w)
                    let b = behavior == .never ? "never" : "always"
                    out.append("H \(b) auto=\(automatic) w=\(name) safe=\(e(s.safeAreaInsets)) adj=\(e(s.adjustedContentInset)) hy=\(start.horizontal.map { r($0.maxY) } ?? "-") htrack=\(start.horizontal.map { r($0.minX) } ?? "-")..\(end.horizontal.map { r($0.maxX) } ?? "-") vx=\(start.vertical.map { r($0.minX) } ?? "-") vtrack=\(start.vertical.map { r($0.minY) } ?? "-")..\(end.vertical.map { r($0.maxY) } ?? "-")")
                    w.isHidden = true
                }
            }
        }
        XCTFail("PROBE\n" + out.joined(separator: "\n"))
    }

    /// Which safe area UIKit's indicator adjustment adds on a side: the device's own band, an added one, a window a
    /// scene holds or not.
    func testSideIndicatorSources() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "the device's own band is a scene window's") }
        var out: [String] = []
        for (where_, added) in [("device", UIEdgeInsets.zero), ("added84", strip)] {
            for inScene in [true, false] {
                for kind in ["plain-never", "table-auto"] {
                    for (name, written) in [("0", UIEdgeInsets.zero), ("r20", .init(top: 0, left: 0, bottom: 0, right: 20)), ("b20", .init(top: 0, left: 0, bottom: 20, right: 0))] {
                        for automatic in [true, false] {
                            let root = UIViewController()
                            root.additionalSafeAreaInsets = added
                            let w: UIWindow
                            if inScene { w = window(scene, root) } else {
                                w = UIWindow(frame: scene.coordinateSpace.bounds); w.rootViewController = root; w.isHidden = false; w.layoutIfNeeded(); spin()
                            }
                            let s: UIScrollView
                            if kind == "plain-never" { s = UIScrollView(frame: root.view.bounds); s.contentInsetAdjustmentBehavior = .never } else {
                                let t = UITableView(frame: root.view.bounds, style: .plain); t.contentInsetAdjustmentBehavior = .automatic; s = t
                            }
                            s.contentSize = CGSize(width: root.view.bounds.width * 3, height: root.view.bounds.height * 4)
                            root.view.addSubview(s)
                            s.automaticallyAdjustsScrollIndicatorInsets = automatic
                            s.verticalScrollIndicatorInsets = written; s.horizontalScrollIndicatorInsets = written
                            w.layoutIfNeeded(); spin()
                            let i = indicators(s, in: w)
                            out.append("S \(where_) scene=\(inScene) \(kind) auto=\(automatic) w=\(name) safe=\(e(s.safeAreaInsets)) vx=\(i.vertical.map { r($0.minX) } ?? "-") hy=\(i.horizontal.map { r($0.maxY) } ?? "-")")
                            w.isHidden = true
                        }
                    }
                }
            }
        }
        XCTFail("PROBE\n" + out.joined(separator: "\n"))
    }

    func testRefreshControlRoom() throws {
        guard let scene = hostedWindowScene() else { throw missing("scene", "UIKit lays out bars and large titles in a window a scene holds") }
        var out: [String] = []
        for title in ["large", "inline"] {
            for behavior in [UIScrollView.ContentInsetAdjustmentBehavior.automatic, .never] {
                let table = UITableViewController(style: .plain)
                table.tableView.register(UITableViewCell.self, forCellReuseIdentifier: "c")
                let source = Rows(); table.tableView.dataSource = source
                let nav = UINavigationController(rootViewController: table)
                nav.navigationBar.prefersLargeTitles = title == "large"
                table.title = "Title"
                table.navigationItem.largeTitleDisplayMode = title == "large" ? .always : .never
                let w = window(scene, nav)
                let tv = table.tableView!
                tv.contentInsetAdjustmentBehavior = behavior
                let refresh = UIRefreshControl()
                tv.refreshControl = refresh
                w.layoutIfNeeded(); spin()
                func line(_ phase: String) -> String {
                    "R \(title) \(behavior == .never ? "never" : "automatic") \(phase): inset=\(e(tv.contentInset)) adj=\(e(tv.adjustedContentInset)) safe=\(e(tv.safeAreaInsets)) view=\(e(table.view.safeAreaInsets)) offset=\(r(tv.contentOffset.y)) refresh=\(r(refresh.frame.minY))..\(r(refresh.frame.maxY)) refreshing=\(refresh.isRefreshing)"
                }
                out.append(line("rest"))
                refresh.beginRefreshing()
                tv.setContentOffset(CGPoint(x: 0, y: -tv.adjustedContentInset.top), animated: false)
                w.layoutIfNeeded(); spin(0.6)
                out.append(line("refreshing"))
                refresh.endRefreshing()
                w.layoutIfNeeded(); spin(0.8)
                out.append(line("ended"))
                w.isHidden = true
                _ = source
            }
        }
        XCTFail("PROBE\n" + out.joined(separator: "\n"))
    }
}

private final class Rows: NSObject, UITableViewDataSource {
    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { 200 }
    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: "c", for: indexPath)
        cell.textLabel?.text = "Row \(indexPath.row)"
        return cell
    }
}
#endif
