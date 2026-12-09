#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// What a root tab's bar item takes from its authored tab: a text tab's title,
/// an image-only tab named by `aria-label` (no title drawn, the name spoken),
/// a text-only tab named by `aria-label` (the name drawn), and a bundled raster
/// that keeps its own colours under `multicolor`.
final class TabFaceItemsIOSTests: XCTestCase {
    private var window: UIWindow?
    private var sessions: [ExactSession] = []
    private var previousAssets: URL?
    private var assets: URL?

    override func setUp() {
        super.setUp()
        UIView.setAnimationsEnabled(false)
        previousAssets = ExactApp.shared.assetRoot
    }

    override func tearDown() {
        for session in sessions { session.destroy() }
        sessions = []
        if let assets { try? FileManager.default.removeItem(at: assets) }
        assets = nil
        if let previousAssets { ExactApp.shared.assetRoot = previousAssets }
        previousAssets = nil
        window?.isHidden = true
        window = nil
        UIView.setAnimationsEnabled(true)
        super.tearDown()
    }

    private func fixture(withRaster: Bool = true) throws -> ExactSession {
        let env = ProcessInfo.processInfo.environment
        let plan = try Data(contentsOf: URL(fileURLWithPath: try XCTUnwrap(env["EXACT_TAB_FACES_PLAN"],
                                                                          "build.mjs --test --ios compiles EXACT_TAB_FACES_PLAN")))
        // The raster the third tab draws, at a root the session's resolver reads. The root is
        // recorded first so `tearDown` removes it even if writing the image throws.
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: root.appendingPathComponent("assets"), withIntermediateDirectories: true)
        assets = root
        if withRaster { try XCTUnwrap(png()).write(to: root.appendingPathComponent("assets/tab-icon.png")) }
        ExactApp.shared.assetRoot = root
        let session = ExactApp.shared.makeSession(label: "tab-face-items")
        sessions.append(session)
        let view = ExactView(session: session)
        let host = UIViewController()
        let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow(frame: CGRect(x: 0, y: 0, width: 402, height: 874))
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.view.addSubview(view)
        self.window = window
        XCTAssertNil(session.boot(plan: plan, size: window.frame.size).error)
        view.frame = host.view.bounds
        view.layoutIfNeeded()
        waitFor("root tab container and selected stack are ready") {
            let navigation = session.presenter.navigationHost
            return navigation.tabController?.viewIfLoaded?.window != nil
                && navigation.tabController?.selectedViewController?.viewIfLoaded?.window != nil
        }
        return session
    }

    private func png() -> Data? {
        let format = UIGraphicsImageRendererFormat.default()
        format.scale = 1
        let image = UIGraphicsImageRenderer(size: CGSize(width: 2, height: 2), format: format).image { context in
            UIColor.red.setFill()
            context.fill(CGRect(x: 0, y: 0, width: 1, height: 2))
            UIColor.blue.setFill()
            context.fill(CGRect(x: 1, y: 0, width: 1, height: 2))
        }
        return image.pngData()
    }

    private func items(_ session: ExactSession) throws -> [UITabBarItem] {
        let tabs = try XCTUnwrap(session.presenter.navigationHost.tabController)
        return try (0..<5).map { try XCTUnwrap(tabs.tabControllers?[$0].tabBarItem) }
    }

    func testTitlesFollowWhatEachTabShows() throws {
        let session = try fixture()
        let items = try items(session)
        XCTAssertEqual(items[0].title, "Home", "a tab with text keeps it under the glyph")
        XCTAssertTrue(items[1].title?.isEmpty ?? true, "an image-only tab draws no title, centred")
        XCTAssertEqual(items[1].accessibilityLabel, "Agent", "and speaks the name aria-label gives it")
        XCTAssertNotNil(items[1].image)
        XCTAssertTrue(items[2].title?.isEmpty ?? true)
        XCTAssertEqual(items[2].accessibilityLabel, "Photo")
        XCTAssertEqual(items[3].title, "Notes", "a text-only tab named by aria-label still draws the name")
        XCTAssertNil(items[3].accessibilityLabel, "it draws the name, so it needs no spoken one")
        XCTAssertTrue(items[4].title?.isEmpty ?? true, "an image-only search tab draws no title")
        XCTAssertEqual(items[4].accessibilityLabel, "Search", "and keeps the authored name, not UIKit's default title")
    }

    func testAMulticolorRasterKeepsItsColoursAndASymbolTakesTheTint() throws {
        let session = try fixture()
        let items = try items(session)
        XCTAssertEqual(items[2].image?.renderingMode, .alwaysOriginal, "the raster keeps its own colours")
        XCTAssertNotEqual(items[1].image?.renderingMode, .alwaysOriginal, "a symbol still takes the bar's tint")
    }

    /// iOS 18's `UITab` path (a phone with a search tab): the built tabs carry the same
    /// titles, names and raster the items do.
    func testBuiltTabsCarryTheFaceAndItsName() throws {
        guard #available(iOS 18.0, *) else { throw XCTSkip("UITab requires iOS 18") }
        let session = try fixture()
        let tabs = try XCTUnwrap(session.presenter.navigationHost.tabController?.tabs)
        XCTAssertEqual(tabs.count, 5, "a phone with a search tab builds the bar from UITabs")
        XCTAssertEqual(tabs[0].title, "Home")
        XCTAssertTrue(tabs[1].title.isEmpty)
        XCTAssertEqual(tabs[1].accessibilityLabel, "Agent")
        XCTAssertTrue(tabs[2].title.isEmpty)
        XCTAssertEqual(tabs[2].accessibilityLabel, "Photo")
        XCTAssertEqual(tabs[2].image?.renderingMode, .alwaysOriginal, "the raster keeps its own colours")
        XCTAssertNotEqual(tabs[1].image?.renderingMode, .alwaysOriginal, "a symbol still takes the bar's tint")
        if #available(iOS 26.1, *) {
            XCTAssertEqual(tabs[2].selectedImage?.renderingMode, .alwaysOriginal, "and its selected image does too")
            XCTAssertNotEqual(tabs[1].selectedImage?.renderingMode, .alwaysOriginal, "a symbol's still takes the bar's tint")
        }
        XCTAssertEqual(tabs[3].title, "Notes", "a text-only tab draws the name it is named by")
        XCTAssertNil(tabs[3].accessibilityLabel)
        XCTAssertTrue(tabs[4] is UISearchTab)
        XCTAssertTrue(tabs[4].title.isEmpty, "an image-only search tab keeps no title")
        XCTAssertEqual(tabs[4].accessibilityLabel, "Search")
    }

    /// A raster that cannot be read leaves the tab its name rather than nothing to show.
    func testATabWhoseRasterDoesNotLoadDrawsItsName() throws {
        let session = try fixture(withRaster: false)
        let items = try items(session)
        XCTAssertNil(items[2].image)
        XCTAssertEqual(items[2].title, "Photo", "the name stands in for the glyph that did not load")
        XCTAssertEqual(items[2].accessibilityLabel, "Photo")
        guard #available(iOS 18.0, *) else { return }
        let tabs = try XCTUnwrap(session.presenter.navigationHost.tabController?.tabs)
        XCTAssertNil(tabs[2].image)
        XCTAssertEqual(tabs[2].title, "Photo")
    }

    /// A cold launch writes the faces before the container is the host's, so the sidebar is
    /// read from the container being built, not `tabController`.
    func testAColdLaunchSidebarKeepsTheNameAnImageOnlyTabSpeaks() throws {
        guard #available(iOS 18.0, *) else { throw XCTSkip("UITab requires iOS 18") }
        let container = TabController()
        container.mode = .tabSidebar
        XCTAssertTrue(NavigationHost.drawsSidebar(container))
        let session = ExactApp.shared.makeSession(label: "tab-face-sidebar")
        sessions.append(session)
        let host = session.presenter.navigationHost
        let tab = UITab(title: "", image: nil, identifier: "panel-agent") { _ in UIViewController() }
        host.builtTabs = [tab]
        let item = UITabBarItem(title: nil, image: nil, tag: 0)
        XCTAssertNil(host.tabController, "the build writes the faces before the container is the host's")
        host.writeBuiltTab(0, item: item, title: "", accessibilityLabel: "Agent",
                           sidebar: NavigationHost.drawsSidebar(container))
        XCTAssertEqual(tab.title, "Agent", "a sidebar draws the name an image-only tab speaks")
        host.writeBuiltTab(0, item: item, title: "", accessibilityLabel: "Agent", sidebar: false)
        XCTAssertEqual(tab.title, "", "a tab bar centres the glyph and draws no title")
    }

    /// A sidebar draws a tab's title as its row's text, so an image-only tab is named there;
    /// a tab bar centres the glyph alone.
    func testASidebarRowDrawsTheNameAnImageOnlyTabSpeaks() {
        XCTAssertEqual(NavigationHost.builtTabTitle("", accessibilityLabel: nil, sidebar: false, platform: "Search"), "Search")
        XCTAssertEqual(NavigationHost.builtTabTitle("", accessibilityLabel: "Search", sidebar: false, platform: "Search"), "")
        XCTAssertEqual(NavigationHost.builtTabTitle("", accessibilityLabel: "Agent", sidebar: true, platform: nil), "Agent")
        XCTAssertEqual(NavigationHost.builtTabTitle("", accessibilityLabel: nil, sidebar: true, platform: "Search"), "Search")
        XCTAssertEqual(NavigationHost.builtTabTitle("Home", accessibilityLabel: nil, sidebar: true, platform: nil), "Home")
    }
}

#endif
