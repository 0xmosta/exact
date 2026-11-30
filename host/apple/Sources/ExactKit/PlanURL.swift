// The network form of the dev plan (LLP 1023 D1–D3, Stage 1): given the app
// URL — the same one a browser opens — resolve the envelope (negotiated
// directly, or through index.html's rel=alternate link), fetch and verify
// the complete plan and asset manifest, hand the verified generation to
// the app for all-session acceptance, and subscribe to the server's events
// so an edit re-fetches. Transactional: a candidate replaces the
// running app only after its bytes hash clean and boot runs; every failure
// keeps the last good app on screen. A rebuild or generation naming changed
// inputs for this binary's native cohort takes no generation: a new plan
// against another native program could boot incorrectly. The host stays
// connected and registered across restarts and takes the next generation for
// its own program. Web-only rebuilds keep the native program and carried state.
// One connection per app (LLP 1031 D11), never per session.
import CryptoKit
import Foundation

/// Shared bounded HTTP pool for a dev connection and its live generation's
/// deferred assets (LLP 1023 D2–D3, LLP 1023.001 §2). One ephemeral URLSession
/// runs on a serial background OperationQueue so chunks stop at each task's
/// ceiling, redirects and final responses stay same-origin, and SHA-256
/// verification runs off the main thread.
final class BoundedFetchPool: @unchecked Sendable {
    struct Failure: Error, LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }
    typealias Completion = (Result<(Data, HTTPURLResponse), Failure>) -> Void

    final class Handle {
        private let cancelBody: () -> Void
        init(_ cancelBody: @escaping () -> Void) { self.cancelBody = cancelBody }
        func cancel() { cancelBody() }
    }

    private final class Box<T>: @unchecked Sendable {
        var value: T
        init(_ value: T) { self.value = value }
    }

    private final class TaskState {
        let limit: Int
        let expectedCount: Int?
        let expectedSHA256: String?
        let completion: Completion
        var task: URLSessionDataTask?
        // Accessed exclusively on the serial delegateQueue.
        var bytes = Data()
        var response: HTTPURLResponse?
        var hasher: SHA256?

        init(limit: Int, expectedCount: Int?, expectedSHA256: String?, completion: @escaping Completion) {
            self.limit = limit
            self.expectedCount = expectedCount
            self.expectedSHA256 = expectedSHA256
            self.completion = completion
            self.hasher = expectedSHA256 != nil ? SHA256() : nil
        }
    }

    private final class Delegate: NSObject, URLSessionDataDelegate, URLSessionTaskDelegate {
        let origin: URL
        private let lock = NSLock()
        private var states: [Int: TaskState] = [:]
        #if DEBUG
        private var offMainVerifications = 0
        private var onMainVerifications = 0
        var verifiedOffMain: Int { lock.withLock { offMainVerifications } }
        var verifiedOnMain: Int { lock.withLock { onMainVerifications } }
        #endif

        init(origin: URL) { self.origin = origin }

        func register(_ id: Int, state: TaskState) { lock.withLock { states[id] = state } }
        private func lookup(_ id: Int) -> TaskState? { lock.withLock { states[id] } }
        private func take(_ id: Int) -> TaskState? { lock.withLock { states.removeValue(forKey: id) } }
        private func drainAll() -> [TaskState] {
            lock.withLock { let all = Array(states.values); states.removeAll(); return all }
        }

        func cancel(_ id: Int) {
            guard let state = take(id) else { return }
            state.task?.cancel()
            state.completion(.failure(Failure(message: "cancelled")))
        }

        private func fail(_ task: URLSessionTask, message: String) {
            guard let state = take(task.taskIdentifier) else { return }
            task.cancel()
            state.completion(.failure(Failure(message: message)))
        }

        func urlSession(
            _ session: URLSession,
            task: URLSessionTask,
            willPerformHTTPRedirection response: HTTPURLResponse,
            newRequest request: URLRequest,
            completionHandler: @escaping (URLRequest?) -> Void
        ) {
            guard lookup(task.taskIdentifier) != nil else {
                completionHandler(nil)
                return
            }
            guard let next = request.url, PlanURL.sameOrigin(next, origin) else {
                completionHandler(nil)
                fail(task, message: "refused cross-origin redirect to \(request.url?.absoluteString ?? "an invalid URL")")
                return
            }
            completionHandler(request)
        }

        func urlSession(
            _ session: URLSession,
            dataTask: URLSessionDataTask,
            didReceive response: URLResponse,
            completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
        ) {
            guard let state = lookup(dataTask.taskIdentifier) else {
                completionHandler(.cancel)
                return
            }
            guard let http = response as? HTTPURLResponse,
                  let final = http.url,
                  PlanURL.sameOrigin(final, origin) else {
                completionHandler(.cancel)
                fail(dataTask, message: "refused a response outside the app origin")
                return
            }
            if state.expectedSHA256 != nil && http.statusCode != 200 {
                completionHandler(.cancel)
                fail(dataTask, message: "HTTP \(http.statusCode)")
                return
            }
            if response.expectedContentLength > Int64(state.limit) {
                completionHandler(.cancel)
                fail(dataTask, message: "response exceeded the \(state.limit)-byte limit")
                return
            }
            state.bytes.removeAll(keepingCapacity: false)
            if response.expectedContentLength > 0 {
                state.bytes.reserveCapacity(min(Int(response.expectedContentLength), 16 * 1024 * 1024))
            }
            state.hasher = state.expectedSHA256 != nil ? SHA256() : nil
            state.response = http
            completionHandler(.allow)
        }

        func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
            guard let state = lookup(dataTask.taskIdentifier) else { return }
            guard data.count <= state.limit - state.bytes.count else {
                fail(dataTask, message: "response exceeded the \(state.limit)-byte limit")
                return
            }
            state.bytes.append(data)
            state.hasher?.update(data: data)
        }

        func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
            guard let state = take(task.taskIdentifier) else { return }
            if let error {
                state.completion(.failure(Failure(message: error.localizedDescription)))
                return
            }
            guard let response = state.response else {
                state.completion(.failure(Failure(message: "response had no HTTP status")))
                return
            }
            if let expectedCount = state.expectedCount, state.bytes.count != expectedCount {
                state.completion(.failure(Failure(message: "response length \(state.bytes.count) did not match expected \(expectedCount)")))
                return
            }
            if let expectedSHA256 = state.expectedSHA256 {
                #if DEBUG
                let onMain = Thread.isMainThread
                lock.lock()
                if onMain { onMainVerifications += 1 } else { offMainVerifications += 1 }
                lock.unlock()
                #endif
                let digest = PlanURL.hex((state.hasher ?? SHA256()).finalize())
                guard digest == expectedSHA256 else {
                    state.completion(.failure(Failure(message: "SHA-256 mismatch")))
                    return
                }
            }
            state.completion(.success((state.bytes, response)))
        }

        func urlSession(_ session: URLSession, didBecomeInvalidWithError error: Error?) {
            let message = error?.localizedDescription ?? "session invalidated"
            for state in drainAll() {
                state.completion(.failure(Failure(message: message)))
            }
        }
    }

    private let delegate: Delegate
    let session: URLSession
    let delegateQueue: OperationQueue
    #if DEBUG
    var verifiedOffMain: Int { delegate.verifiedOffMain }
    var verifiedOnMain: Int { delegate.verifiedOnMain }
    #endif

    init(origin: URL) {
        let queue = OperationQueue()
        queue.name = "dev.exact.plan-url.fetch"
        queue.maxConcurrentOperationCount = 1
        let config = URLSessionConfiguration.ephemeral
        config.requestCachePolicy = .reloadIgnoringLocalCacheData
        config.urlCache = nil
        config.timeoutIntervalForRequest = 10
        config.timeoutIntervalForResource = 30
        let delegate = Delegate(origin: origin)
        self.delegateQueue = queue
        self.delegate = delegate
        self.session = URLSession(configuration: config, delegate: delegate, delegateQueue: queue)
    }

    deinit {
        session.invalidateAndCancel()
    }

    @discardableResult
    func start(
        _ request: URLRequest,
        limit: Int,
        expectedCount: Int? = nil,
        expectedSHA256: String? = nil,
        completion: @escaping Completion
    ) -> Handle {
        let task = session.dataTask(with: request)
        let id = task.taskIdentifier
        let state = TaskState(limit: limit, expectedCount: expectedCount, expectedSHA256: expectedSHA256, completion: completion)
        state.task = task
        delegate.register(id, state: state)
        task.resume()
        return Handle { [weak delegate] in delegate?.cancel(id) }
    }

    /// Synchronous verified fetch for an on-demand deferred asset. Safe on any
    /// thread including main because URLSession delegates and SHA-256 run on
    /// `delegateQueue`, never on main.
    func fetchVerifiedSync(_ url: URL, count: Int, sha256: String) throws -> Data {
        precondition(OperationQueue.current !== delegateQueue, "cannot block the fetch pool's delegate queue")
        var request = URLRequest(url: url)
        request.setValue("no-cache", forHTTPHeaderField: "Cache-Control")
        let done = DispatchSemaphore(value: 0)
        let outcome = Box<Result<Data, Error>>(.failure(Failure(message: "no response")))
        _ = start(request, limit: count, expectedCount: count, expectedSHA256: sha256) { result in
            outcome.value = result.map(\.0).mapError { $0 as Error }
            done.signal()
        }
        done.wait()
        return try outcome.value.get()
    }
}

/// Private read-only temp file for a verified deferred asset that should not
/// stay in heap memory (such as `.tex` GPU textures). Owned by the shared asset
/// holder rather than a single resolver's temp directory, so releasing an older
/// generation never deletes a file still referenced by its successor.
private final class DeferredSpoolFile: @unchecked Sendable {
    let url: URL

    init(_ bytes: Data) throws {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("exact-dev-asset-\(UUID().uuidString)")
        try bytes.write(to: url, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o400], ofItemAtPath: url.path)
        self.url = url
    }

    deinit {
        try? FileManager.default.removeItem(at: url)
    }
}

/// Shared on-demand payload holder for one `(name, sha256, count)` card.
/// Reused across generations with the exact same digest to coalesce concurrent
/// reads and avoid re-downloading unchanged assets without retaining old pools.
private final class SharedDeferredAsset: @unchecked Sendable {
    private final class Attempt {
        var result: Result<Data, Error>?
    }

    let sha256: String
    let count: Int
    let isTexture: Bool
    private let condition = NSCondition()
    private var cachedData: Data?
    private var spooled: DeferredSpoolFile?
    private var activeAttempt: Attempt?

    init(sha256: String, count: Int, isTexture: Bool, preloaded: Data? = nil) {
        self.sha256 = sha256
        self.count = count
        self.isTexture = isTexture
        if let preloaded {
            if isTexture, let file = try? DeferredSpoolFile(preloaded) { spooled = file }
            else { cachedData = preloaded }
        }
    }

    func loadedBytes() -> Data? {
        condition.lock()
        let data = cachedData
        let file = spooled
        condition.unlock()
        if let data { return data }
        if let file { return try? Data(contentsOf: file.url) }
        return nil
    }

    func load(cacheBytes: Bool, fetch: () throws -> Data) throws -> Data {
        condition.lock()
        if let data = cachedData {
            condition.unlock()
            return data
        }
        if let file = spooled {
            condition.unlock()
            return try Data(contentsOf: file.url)
        }
        if let attempt = activeAttempt {
            while attempt.result == nil { condition.wait() }
            let result = attempt.result!
            condition.unlock()
            return try result.get()
        }
        let attempt = Attempt()
        activeAttempt = attempt
        condition.unlock()

        let result = Result { try fetch() }
        var newSpool: DeferredSpoolFile?
        if case let .success(data) = result, isTexture || !cacheBytes {
            newSpool = try? DeferredSpoolFile(data)
        }

        condition.lock()
        if case let .success(data) = result {
            if let newSpool { spooled = newSpool }
            else { cachedData = data }
        }
        attempt.result = result
        if activeAttempt === attempt { activeAttempt = nil }
        condition.broadcast()
        condition.unlock()

        return try result.get()
    }
}

/// One generation's deferred asset table (`assets/*` except
/// `assets/exact-tables.json`, plus `deck/*`). Retained by the generation's
/// `AssetResolver`, keeping `pool` alive for as long as that resolver lives.
private final class DeferredAssetStore: @unchecked Sendable {
    struct Entry {
        let url: URL
        let shared: SharedDeferredAsset
    }

    let pool: BoundedFetchPool
    private let entries: [String: Entry]

    init(pool: BoundedFetchPool, entries: [String: Entry]) {
        self.pool = pool
        self.entries = entries
    }

    func reusable(for name: String, sha256: String, count: Int) -> SharedDeferredAsset? {
        guard let entry = entries[name], entry.shared.sha256 == sha256, entry.shared.count == count else { return nil }
        return entry.shared
    }

    func loadedBytes(for name: String, sha256: String, count: Int) -> Data? {
        reusable(for: name, sha256: sha256, count: count)?.loadedBytes()
    }

    func read(_ name: String, cacheBytes: Bool) throws -> Data? {
        guard let entry = entries[name] else { return nil }
        let shared = entry.shared
        return try shared.load(cacheBytes: cacheBytes) {
            try pool.fetchVerifiedSync(entry.url, count: shared.count, sha256: shared.sha256)
        }
    }
}

final class PlanURL: NSObject, URLSessionDataDelegate, PlanConnection {
    static let envelopeType = "application/vnd.exact.envelope+json"
    /// A dev loop's answer while its producers start, or after their start
    /// failed (llp/1023.001; host/web/dev-phase.mjs): a status, not a failure.
    static let devStatusType = "application/vnd.exact.dev-status+json"
    static let pageLimit = 64 * 1024
    static let envelopeLimit = 64 * 1024
    /// The asset index the envelope names (update/src/lib.rs `MAX_ASSET_INDEX_BYTES`).
    static let assetIndexLimit = 4 * 1024 * 1024
    static let planLimit = 64 * 1024 * 1024
    static let assetLimit = 64 * 1024 * 1024
    /// One event frame: 1 MiB, the design server's own line limit, since a large plan's copies (forma/1.17 `inspect`)
    /// pass 64 KiB (a generated 20,000-copy map: 85 KB).
    static let eventLimit = 1024 * 1024
    static let generationLimit = 256 * 1024 * 1024

    struct Generation {
        let identity: String
        let plan: Data
        let assets: AssetResolver
        let module: ExactModule?
    }
    private struct Revision: Equatable {
        let epoch: String
        let seq: Int
        let identity: String
        let program: String?
    }
    private struct FileCard {
        let name: String
        let url: URL
        let sha: String
        let count: Int
        var canonical: String {
            let named = name.isEmpty ? "" : ",\"name\":" + PlanURL.quote(name)
            return "{\"bytes\":\(count)\(named),\"sha256\":\(PlanURL.quote(sha))}"
        }
    }

    static func isURL(_ value: String) -> Bool {
        value.hasPrefix("http://") || value.hasPrefix("https://")
    }

    /// URL.origin, including the scheme's default port.
    static func sameOrigin(_ a: URL, _ b: URL) -> Bool {
        guard let aScheme = a.scheme?.lowercased(), let bScheme = b.scheme?.lowercased(),
              let aHost = a.host?.lowercased(), let bHost = b.host?.lowercased(),
              let aDefault = defaultPort(aScheme), let bDefault = defaultPort(bScheme) else { return false }
        return aScheme == bScheme && aHost == bHost && (a.port ?? aDefault) == (b.port ?? bDefault)
    }
    private static func defaultPort(_ scheme: String) -> Int? {
        switch scheme { case "http": return 80; case "https": return 443; default: return nil }
    }

    /// The app owns the identity: replacing a connection must not restart an
    /// already current app, while another kind of apply invalidates the identity.
    static func open(_ page: String, program: String? = nil, acceptProgram: @escaping (String?) -> Bool, current: @escaping () -> String?, plan: @escaping () -> String? = { nil }, assets: @escaping () -> AssetResolver? = { nil }, design: @escaping (String) -> String = { _ in "unsupported" }, channel: @escaping ([String: Any]) -> Void = { _ in }, apply: @escaping (Generation, String, Bool, @escaping (ReplacementCompletion) -> Void) -> ExactApplyResult) -> PlanURL? {
        guard let u = URL(string: page), u.host != nil, sameOrigin(u, u) else {
            fputs("exact url: not an HTTP app URL: \(page)\n", stderr)
            return nil
        }
        let connection = PlanURL(u, acceptProgram: acceptProgram, current: current, plan: plan, assets: assets, design: design, channel: channel, apply: apply)
        // The program the app already runs (a connection replaced): the one
        // this connection takes.
        connection.adopted = program
        connection.resolveAndBoot()
        return connection
    }

    /// `app`'s one connection to `page` (`ExactApp.connect`): its program
    /// pinned to the one the app runs, its generations applied to every
    /// session together, its notices in the app's dev pills.
    static func open(for app: ExactApp, _ page: String) -> PlanURL? {
        let connection = open(page, program: app.devProgram, acceptProgram: { [weak app] program in
            guard let app else { return false }
            if let old = app.devProgram { return old == program }
            app.devProgram = program
            return true
        }, current: { [weak app] in app?.devGeneration }, plan: { [weak app] in app?.sessions.first { $0.booted && $0.state != .destroyed }?.runtime.planDigest() }, assets: { [weak app] in app?.resolver }, design: { [weak app] in app?.design($0) ?? "closed" }, channel: { [weak app] in app?.channel($0) }, apply: { [weak app] candidate, label, now, finished in
            guard let app else { return .refused("app closed") }
            // A closed connection applies nothing, so the one asking is the open one.
            return app.applyTogether(candidate.plan, label: label, resolver: candidate.assets, token: 0, identity: candidate.identity, module: candidate.module, development: true, now: now, producer: app.connection, commit: { true }, finished: finished)
        })
        connection?.onDevNotice = { [weak app] in app?.showDevStatus($0) } // the old one's went at its close
        return connection
    }

    let page: URL
    private let currentGeneration: () -> String?
    private let runningPlan: () -> String?
    private let liveAssets: () -> AssetResolver?
    /// The candidate, its label, whether Reload asked for it, and its later outcome.
    private let applyGeneration: (Generation, String, Bool, @escaping (ReplacementCompletion) -> Void) -> ExactApplyResult
    /// A live design batch or snapshot (LLP 1121 stage 4) applied to the
    /// app; answers applied, stale, structure or refused.
    private let applyDesign: (String) -> String
    /// A build-channel frame (LLP 1122 D4): a hello with a new nonce, or a
    /// command (`BuildChannel.commands`).
    private let channel: ([String: Any]) -> Void
    private let acceptProgram: (String?) -> Bool
    var terminal: String? { didSet { tellNotice() } }
    private(set) var devStatus: DevLoopStatus? { didSet { tellNotice() } }
    /// The first line of the last save's error, until a generation is taken
    /// (LLP 1159.001 D1): the app on screen is older than the source.
    private(set) var refused: String? { didSet { tellNotice() } }
    /// The last connection failure to the dev server, cleared on reconnect (LLP 1156.008.000 D6.7).
    private(set) var connectionError: String? { didSet { tellNotice() } }
    /// What the window's dev pill says (`DevNotice`).
    var notice: DevNotice? { devStatus.map(DevNotice.loop) ?? (terminal != nil ? .stale : refused.map(DevNotice.refused) ?? connectionError.map(DevNotice.disconnected)) }
    /// Told each change of `notice`; nil when nothing is left to say.
    var onDevNotice: ((DevNotice?) -> Void)?
    private var told: DevNotice?
    private func tellNotice() {
        let now = closed ? nil : notice
        guard now != told else { return }
        told = now
        onDevNotice?(now)
    }
    /// Where a status line goes (stderr; a test's own).
    var log: (String) -> Void = { fputs("exact url: \($0)\n", stderr) }
    /// The program of the last generation this host took (or the app ran
    /// when this connection opened): the only one it takes again.
    private var adopted: String?
    private var observed: Revision?
    private var retiredEpochs = Set<String>()
    private var pending: Revision?
    private var stream: URLSessionDataTask?
    private var buffer = Data()
    private var retrySeconds = 1.0
    private var closed = false
    private var resolution: UInt64 = 0
    private var applyNow = false
    private var resolutionStarted = ProcessInfo.processInfo.systemUptime
    private var fetches: [UUID: BoundedFetchPool.Handle] = [:]
    /// Shared payload fetch pool; kept alive by live deferred resolvers until they release it.
    private(set) var fetchPool: BoundedFetchPool?
    private var streamSession: URLSession?

    private func activeFetchPool() -> BoundedFetchPool {
        if let fetchPool { return fetchPool }
        let pool = BoundedFetchPool(origin: page)
        fetchPool = pool
        return pool
    }

    private func activeStreamSession() -> URLSession {
        if let streamSession { return streamSession }
        let config = URLSessionConfiguration.ephemeral
        config.requestCachePolicy = .reloadIgnoringLocalCacheData
        config.waitsForConnectivity = true
        config.timeoutIntervalForResource = 3600 * 24
        let session = URLSession(configuration: config, delegate: self, delegateQueue: .main)
        streamSession = session
        return session
    }

    private init(_ page: URL, acceptProgram: @escaping (String?) -> Bool, current: @escaping () -> String?, plan: @escaping () -> String?, assets: @escaping () -> AssetResolver?, design: @escaping (String) -> String, channel: @escaping ([String: Any]) -> Void, apply: @escaping (Generation, String, Bool, @escaping (ReplacementCompletion) -> Void) -> ExactApplyResult) {
        self.page = page
        self.acceptProgram = acceptProgram
        currentGeneration = current
        runningPlan = plan
        liveAssets = assets
        applyGeneration = apply
        applyDesign = design
        self.channel = channel
    }

    @discardableResult
    private func beginResolution(now: Bool = false) -> UInt64 {
        applyNow = now
        resolution &+= 1
        resolutionStarted = ProcessInfo.processInfo.systemUptime
        pending = nil
        Array(fetches.values).forEach { $0.cancel() }
        fetches.removeAll()
        // A snapshot fetch cancelled with the rest: the generation this
        // resolves syncs its design once applied.
        syncing = false
        waitingFrames.removeAll()
        return resolution
    }

    func close() {
        closed = true
        tellNotice() // what it said leaves the windows with it
        beginResolution()
        stream?.cancel()
        stream = nil
        reports.removeAll()
        reporting?.handle.cancel()
        reporting = nil
        fetchPool = nil
        streamSession?.invalidateAndCancel()
        streamSession = nil
    }

    func reload() {
        terminal = nil
        resolveAndBoot(now: true)
    }

    // MARK: discovery and immutable generation fetches (LLP 1023 D1–D3)

    private static func failureDetail(_ result: Result<(Data, HTTPURLResponse), BoundedFetchPool.Failure>) -> String {
        switch result {
        case let .success((_, http)): return "HTTP \(http.statusCode)"
        case let .failure(failure): return failure.message
        }
    }

    private func resolveAndBoot(now: Bool = false) {
        guard !closed else { return }
        stream?.cancel()
        stream = nil
        let generation = beginResolution(now: now)
        var request = URLRequest(url: page)
        request.setValue("\(PlanURL.envelopeType), text/html;q=0.9", forHTTPHeaderField: "Accept")
        request.setValue("no-cache", forHTTPHeaderField: "Cache-Control")
        fetch(request, limit: PlanURL.pageLimit, generation: generation) { [weak self] result in
            guard let self else { return }
            if case let .success((data, http)) = result, http.statusCode != 200,
               (http.value(forHTTPHeaderField: "Content-Type") ?? "").lowercased().contains(PlanURL.devStatusType),
               let body = try? JSONSerialization.jsonObject(with: data) as? [String: Any], let message = body["message"] as? String {
                self.loopSaid(body["status"] as? String == "failed" ? .failed(message) : .preparing(message),
                              retry: http.value(forHTTPHeaderField: "Retry-After").flatMap(Double.init), generation: generation)
                return
            }
            guard case let .success((data, http)) = result, http.statusCode == 200 else {
                self.failed("cannot reach \(self.page): \(PlanURL.failureDetail(result))", generation: generation)
                return
            }
            let base = http.url ?? self.page
            let type = (http.value(forHTTPHeaderField: "Content-Type") ?? "").lowercased()
            if type.contains("json") || data.first == UInt8(ascii: "{") {
                self.takeEnvelope(data, base: base, subscribe: true, generation: generation, expected: nil)
            } else if let href = PlanURL.envelopeLink(in: data),
                      let url = URL(string: href, relativeTo: base)?.absoluteURL,
                      PlanURL.sameOrigin(url, self.page) {
                self.fetchEnvelope(url, subscribe: true, generation: generation, expected: nil)
            } else {
                self.failed("\(base) has no same-origin Exact envelope", generation: generation)
            }
        }
    }

    private func fetchEnvelope(_ url: URL, subscribe: Bool, generation: UInt64, expected: Revision?) {
        var request = URLRequest(url: url)
        request.setValue(PlanURL.envelopeType, forHTTPHeaderField: "Accept")
        fetch(request, limit: PlanURL.envelopeLimit, generation: generation) { [weak self] result in
            guard let self else { return }
            guard case let .success((data, response)) = result, response.statusCode == 200 else {
                // Immutable snapshots are bounded on the server. Discovery
                // supplies the latest snapshot if this URL has expired.
                self.failed("cannot fetch the envelope at \(url): \(PlanURL.failureDetail(result))", generation: generation)
                return
            }
            self.takeEnvelope(data, base: response.url ?? url, subscribe: subscribe, generation: generation, expected: expected)
        }
    }

    private func fetch(_ request: URLRequest, limit: Int, generation: UInt64,
                       expectedCount: Int? = nil, expectedSHA256: String? = nil,
                       completion: @escaping (Result<(Data, HTTPURLResponse), BoundedFetchPool.Failure>) -> Void) {
        let id = UUID()
        let handle = activeFetchPool().start(request, limit: limit, expectedCount: expectedCount, expectedSHA256: expectedSHA256) { [weak self] result in
            DispatchQueue.main.async {
                guard let self else { return }
                self.fetches.removeValue(forKey: id)
                guard !self.closed, generation == self.resolution else { return }
                completion(result)
            }
        }
        fetches[id] = handle
    }

    static func envelopeLink(in html: Data) -> String? {
        let text = String(decoding: html.prefix(16384), as: UTF8.self)
        guard let type = text.range(of: envelopeType) else { return nil }
        guard let open = text.range(of: "<link", options: .backwards, range: text.startIndex..<type.lowerBound),
              let close = text.range(of: ">", range: type.upperBound..<text.endIndex) else { return nil }
        let tag = text[open.lowerBound..<close.upperBound]
        for quote in ["\"", "'"] {
            if let start = tag.range(of: "href=" + quote), let end = tag.range(of: quote, range: start.upperBound..<tag.endIndex) {
                return String(tag[start.upperBound..<end.lowerBound]).replacingOccurrences(of: "&amp;", with: "&")
            }
        }
        return nil
    }

    private static func count(_ value: Any?) -> Int? {
        guard let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID() else { return nil }
        let n = number.doubleValue
        guard n >= 0, n <= 9_007_199_254_740_991, n.rounded(.down) == n else { return nil }
        return Int(n)
    }
    private static func digest(_ value: Any?) -> String? {
        guard let text = value as? String, text.utf8.count == 64,
              text.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else { return nil }
        return text
    }
    private static func safeName(_ name: String) -> Bool {
        !name.isEmpty && !name.contains(":") && !name.contains("\\") && !name.contains("\0") &&
            name.split(separator: "/", omittingEmptySubsequences: false).allSatisfy { !$0.isEmpty && $0 != "." && $0 != ".." }
    }
    private func card(_ row: [String: Any], name: String, base: URL) -> FileCard? {
        guard let path = row["url"] as? String, let url = URL(string: path, relativeTo: base)?.absoluteURL,
              PlanURL.sameOrigin(url, page), let sha = PlanURL.digest(row["sha256"]),
              let count = PlanURL.count(row["bytes"]), count <= (name.isEmpty ? PlanURL.planLimit : PlanURL.assetLimit) else { return nil }
        return FileCard(name: name, url: url, sha: sha, count: count)
    }
    private static func nativeProgram(_ row: [String: Any]) -> String? {
        let compat = BakedCompatibility.json
        guard let cohort = compat["id"] as? String, let target = compat["target"] as? String,
              let programs = row["nativePrograms"] as? [String: Any] else { return nil }
        return digest(programs[target + "/" + cohort])
    }
    private static func revision(_ row: [String: Any]) -> Revision? {
        guard let epoch = row["epoch"] as? String, !epoch.isEmpty, epoch.utf8.count <= 128,
              let seq = count(row["seq"]), let identity = digest(row["generation"]) else { return nil }
        return Revision(epoch: epoch, seq: seq, identity: identity, program: nativeProgram(row))
    }

    /// A new epoch resets ordering; an already retired epoch cannot return.
    /// All fetch completions also carry a local resolution, so a response
    /// started before a newer announcement cannot commit afterward.
    private func observe(_ revision: Revision) -> Bool {
        // A revision naming no program for this host's cohort and target is
        // refused. A known program is the only one the host takes; until one
        // is known the session pins the first (`acceptProgram`), except while
        // it waits: it cannot tell its own program returning from a rebuilt
        // one, so it pins nothing until Reload or a relaunch.
        guard revision.program != nil else { waitForProgram(); return false }
        if let known = adopted {
            guard revision.program == known else { waitForProgram(); return false }
        } else if terminal != nil || !acceptProgram(revision.program) {
            waitForProgram()
            return false
        }
        if let old = observed {
            if old.epoch == revision.epoch {
                guard revision.seq >= old.seq, revision.seq != old.seq || revision.identity == old.identity else { return false }
            } else {
                guard !retiredEpochs.contains(revision.epoch) else { return false }
                retiredEpochs.insert(old.epoch)
            }
        }
        observed = revision
        if let program = revision.program { adopted = program }
        if terminal != nil {
            terminal = nil
            status("dev: the server runs this host's native code again")
        }
        return true
    }

    /// An envelope's cards, read before its asset index arrives.
    private struct Head {
        let json: [String: Any]
        let base: URL
        let plan: FileCard
        let module: [String: FileCard]
        let moduleCanonical: String
        let rust: [String: FileCard]
        let rustCanonical: String
        let total: Int
    }

    private func takeEnvelope(_ data: Data, base: URL, subscribe shouldSubscribe: Bool, generation: UInt64, expected: Revision?) {
        loopDone()
        connectionError = nil
        guard data.count <= PlanURL.envelopeLimit, PlanURL.sameOrigin(base, page),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any], PlanURL.count(json["exact"]) == 1,
              let planRow = json["plan"] as? [String: Any], let plan = card(planRow, name: "", base: base) else {
            failed("invalid or unsupported envelope at \(base)", generation: generation)
            return
        }
        var total = plan.count
        var module: [String: FileCard] = [:]
        if let row = json["module"] {
            guard let rows = row as? [String: Any], Set(rows.keys) == Set(["native", "receipt", "web"]) else {
                failed("invalid module manifest", generation: generation); return
            }
            for key in ["native", "receipt", "web"] {
                guard let row = rows[key] as? [String: Any], let file = card(row, name: "", base: base),
                      file.count <= (key == "receipt" ? 1024 * 1024 : 32 * 1024 * 1024),
                      file.count <= PlanURL.generationLimit - total else {
                    failed("invalid or oversized module card", generation: generation); return
                }
                module[key] = file; total += file.count
            }
        }
        let moduleCanonical = module.isEmpty ? "" : ",\"module\":{" + ["native", "receipt", "web"].map { PlanURL.quote($0) + ":" + module[$0]!.canonical }.joined(separator: ",") + "}"
        var rustCanonical = ""
        var rustModule: [String: FileCard] = [:]
        if let raw = json["rust"] {
            guard let variants = raw as? [String: Any], !variants.isEmpty,
                  Set(variants.keys).isSubset(of: Set(["native", "tiered", "wasm"])) else {
                failed("invalid Rust module manifest", generation: generation); return
            }
            let policy = ExactApp.shared.rustPolicy
            var canonicalVariants: [String] = []
            for key in variants.keys.sorted() {
                guard let variant = variants[key] as? [String: Any],
                      Set(variant.keys) == Set(key != "wasm" ? ["module", "receipt", "target"] : ["module", "receipt"]) else {
                    failed("invalid Rust executor manifest", generation: generation); return
                }
                var cards: [String: FileCard] = [:]
                for name in ["module", "receipt"] {
                    guard let row = variant[name] as? [String: Any], let file = card(row, name: "", base: base),
                          file.count <= (name == "receipt" ? 1 << 20 : 32 << 20), file.count <= PlanURL.generationLimit - total else {
                        failed("invalid or oversized Rust module card", generation: generation); return
                    }
                    cards[name] = file; total += file.count
                }
                let target = variant["target"] as? String
                if key != "wasm" && (target == nil || target!.isEmpty) {
                    failed("missing Rust native target", generation: generation); return
                }
                let targetCanonical = target.map { ",\"target\":" + PlanURL.quote($0) } ?? ""
                canonicalVariants.append(PlanURL.quote(key) + ":{\"module\":" + cards["module"]!.canonical + ",\"receipt\":" + cards["receipt"]!.canonical + targetCanonical + "}")
                if key == policy.mode && (key == "wasm" || target == policy.target) {
                    rustModule = ["receipt": cards["receipt"]!, "native": cards["module"]!]
                }
            }
            guard !rustModule.isEmpty || (policy.mode == "off" && !module.isEmpty) else {
                failed("no Rust replacement matching this binary's executor and target", generation: generation); return
            }
            rustCanonical = ",\"rust\":{" + canonicalVariants.joined(separator: ",") + "}"
        }
        let head = Head(json: json, base: base, plan: plan, module: module, moduleCanonical: moduleCanonical, rust: rustModule, rustCanonical: rustCanonical, total: total)
        // The asset cards are in the index the envelope names, and resolve
        // against the URL it names the index by, not a redirect's target, as
        // the update store and the web clients resolve them
        // (update/src/envelope.rs). No index, no assets.
        guard let indexRow = json["assets"] else {
            takeRoster([], base: base, head: head, subscribe: shouldSubscribe, generation: generation, expected: expected)
            return
        }
        guard let row = indexRow as? [String: Any], let index = card(row, name: "assets.json", base: base),
              let count = PlanURL.count(row["count"]), index.count <= PlanURL.assetIndexLimit else {
            failed("invalid or oversized asset index card at \(base)", generation: generation)
            return
        }
        var request = URLRequest(url: index.url)
        request.setValue("no-cache", forHTTPHeaderField: "Cache-Control")
        fetch(request, limit: index.count, generation: generation, expectedCount: index.count, expectedSHA256: index.sha) { [weak self] result in
            guard let self else { return }
            guard case let .success((body, _)) = result,
                  let list = (try? JSONSerialization.jsonObject(with: body) as? [String: Any])?["assets"] as? [[String: Any]],
                  list.count == count else {
                self.failed("cannot verify the asset index \(index.url)", generation: generation)
                return
            }
            self.takeRoster(list, base: index.url, head: head, subscribe: shouldSubscribe, generation: generation, expected: expected)
        }
    }

    private static func isDeferredAsset(_ name: String) -> Bool {
        (name.hasPrefix("assets/") || name.hasPrefix("deck/")) && name != "assets/exact-tables.json"
    }

    private func takeRoster(_ rows: [[String: Any]], base: URL, head: Head, subscribe shouldSubscribe: Bool, generation: UInt64, expected: Revision?) {
        guard PlanURL.sameOrigin(base, page) else {
            failed("the asset index at \(base) is not on \(page)", generation: generation)
            return
        }
        var assets: [FileCard] = []
        var names = Set<String>()
        var total = head.total
        for row in rows {
            guard let name = row["name"] as? String, PlanURL.safeName(name), names.insert(name).inserted,
                  let asset = card(row, name: name, base: base), asset.count <= PlanURL.generationLimit - total else {
                failed("invalid, duplicate, or oversized asset manifest at \(base)", generation: generation)
                return
            }
            total += asset.count
            assets.append(asset)
        }
        assets.sort { $0.name.utf8.lexicographicallyPrecedes($1.name.utf8) }
        let json = head.json, plan = head.plan
        let canonical = "{\"assets\":[" + assets.map(\.canonical).joined(separator: ",") + "]" + head.moduleCanonical + ",\"plan\":" + plan.canonical + head.rustCanonical + "}"
        let identity = PlanURL.hash(Data(canonical.utf8))
        if let dev = json["dev"] as? [String: Any] {
            // A valid envelope first, so a refused one pins no program.
            guard let revision = PlanURL.revision(dev), revision.identity == identity,
                  expected == nil || revision == expected,
                  let path = dev["events"] as? String, let events = URL(string: path, relativeTo: head.base)?.absoluteURL,
                  PlanURL.sameOrigin(events, page) else {
                failed("invalid or obsolete dev generation at \(head.base)", generation: generation)
                return
            }
            guard observe(revision) else {
                // Built for other native code: no generation, but the
                // stream, so the build stays registered and takes the next
                // one for its own.
                if terminal != nil { if shouldSubscribe { subscribe(events) }; return }
                failed("invalid or obsolete dev generation at \(head.base)", generation: generation)
                return
            }
            pending = revision
            if shouldSubscribe { subscribe(events) }
        } else if json["dev"] != nil || expected != nil {
            failed("missing dev generation identity at \(head.base)", generation: generation)
            return
        }
        // Subscribe before payloads finish: hello repairs an edit between
        // discovery and the stream opening, including an asset-only edit.
        guard currentGeneration() != identity else { refused = nil; pending = nil; return }
        fetchGeneration(plan: plan, assets: assets, module: head.module, rust: head.rust, identity: identity, generation: generation)
    }

    /// At most four eager payloads are in flight over the shared pool. Every
    /// card keeps its own byte bound and off-main SHA-256 verification.
    /// `assets/` (except `assets/exact-tables.json`) and `deck/` defer until
    /// read, reusing unchanged `(name, sha256, count)` entries from the live
    /// generation (matching `host/web/dev.js`).
    private func fetchGeneration(plan: FileCard, assets: [FileCard], module: [String: FileCard], rust: [String: FileCard], identity: String, generation: UInt64) {
        let payloadStarted = ProcessInfo.processInfo.systemUptime
        let envelopeMs = (payloadStarted - resolutionStarted) * 1000
        let live = liveAssets()
        let liveStore = live?.retained as? DeferredAssetStore
        var eagerBytes: [String: Data] = [:]
        var eagerToFetch: [FileCard] = []
        var deferredAssets: [FileCard] = []
        for asset in assets {
            if PlanURL.isDeferredAsset(asset.name) {
                deferredAssets.append(asset)
            } else if let reused = live?.verifiedBytes(asset.name, digest: asset.sha, count: asset.count)
                        ?? liveStore?.loadedBytes(for: asset.name, sha256: asset.sha, count: asset.count) {
                eagerBytes[asset.name] = reused
            } else {
                eagerToFetch.append(asset)
            }
        }
        let cards = [plan] + eagerToFetch + [module, rust].flatMap { files in ["receipt", "native"].compactMap { files[$0] } }
        var payloads = [Data](repeating: Data(), count: cards.count)
        var nextIndex = 0, active = 0, completed = 0
        var stopped = false
        func refuse(_ message: String) {
            guard !stopped else { return }
            stopped = true
            Array(fetches.values).forEach { $0.cancel() }
            fetches.removeAll()
            failed(message, generation: generation)
        }
        func pump() {
            guard !stopped, !closed, terminal == nil, generation == resolution else { return }
            if completed == cards.count {
                stopped = true
                pending = nil
                if currentGeneration() != identity {
                    let javascriptIndex = 1 + eagerToFetch.count
                    let rustIndex = javascriptIndex + (module.isEmpty ? 0 : 2)
                    let javascript = module.isEmpty ? nil : ExactModule(receipt: payloads[javascriptIndex], bytecode: payloads[javascriptIndex + 1])
                    let rustModule = rust.isEmpty ? nil : ExactModule(receipt: payloads[rustIndex], bytecode: payloads[rustIndex + 1])
                    do {
                        let logic = try DevelopmentModules.combine(javascript: javascript, rust: rustModule)
                        for (offset, card) in eagerToFetch.enumerated() {
                            eagerBytes[card.name] = payloads[offset + 1]
                        }
                        let deferredStore = buildDeferredStore(deferredAssets, live: liveAssets() ?? live)
                        let allNames = assets.map(\.name)
                        let digests = Dictionary(uniqueKeysWithValues: assets.map { ($0.name, $0.sha) })
                        let resolver = try AssetResolver(
                            root: FileManager.default.temporaryDirectory,
                            names: allNames,
                            verified: eagerBytes,
                            digests: digests,
                            retained: deferredStore,
                            read: deferredStore.map { store in { name, cacheBytes in try store.read(name, cacheBytes: cacheBytes) } }
                        )
                        let candidate = Generation(identity: identity, plan: payloads[0], assets: resolver, module: logic)
                        payloads.removeAll()
                        let fetched = ProcessInfo.processInfo.systemUptime
                        var completed = false
                        let finished: (ReplacementCompletion) -> Void = { [weak self] result in
                            guard let self, !closed, generation == resolution, !completed else { return }
                            completed = true
                            switch result {
                            case .applied:
                                refused = nil
                                syncDesign()
                                status(String(format: "generation %@: envelope %.1f ms, payloads %.1f ms, preparation %.1f ms", String(identity.prefix(12)), envelopeMs, (fetched - payloadStarted) * 1000, (ProcessInfo.processInfo.systemUptime - fetched) * 1000))
                            case .ended(.refused, let reason):
                                refused = reason
                                status("the host refused the generation; keeping the running app")
                            case .ended(let outcome, _):
                                status(outcome == .superseded ? "generation superseded by a newer candidate" : "generation dropped because its sessions were destroyed")
                            }
                        }
                        let result = applyGeneration(candidate, "generation ← " + (page.host ?? ""), applyNow, finished)
                        if !completed {
                            switch result {
                            case .applied: finished(.applied)
                            case .held(let reason): status("replacement held: " + reason)
                            case .refused(let reason): finished(.ended(.refused, reason))
                            }
                        }
                    } catch {
                        failed("cannot prepare generation payloads: \(error.localizedDescription); keeping the running app", generation: generation)
                    }
                }
                return
            }
            while !stopped && active < 4 && nextIndex < cards.count {
                let index = nextIndex, card = cards[index]
                nextIndex += 1
                active += 1
                var request = URLRequest(url: card.url)
                request.setValue("no-cache", forHTTPHeaderField: "Cache-Control")
                fetch(request, limit: card.count, generation: generation, expectedCount: card.count, expectedSHA256: card.sha) { result in
                    guard !stopped else { return }
                    active -= 1
                    guard case let .success((data, _)) = result else {
                        refuse("cannot verify \(card.url); keeping the running app")
                        return
                    }
                    payloads[index] = data
                    completed += 1
                    pump()
                }
            }
        }
        pump()
    }

    private func buildDeferredStore(_ cards: [FileCard], live: AssetResolver?) -> DeferredAssetStore? {
        guard !cards.isEmpty else { return nil }
        let liveStore = live?.retained as? DeferredAssetStore
        var entries: [String: DeferredAssetStore.Entry] = [:]
        entries.reserveCapacity(cards.count)
        for card in cards {
            let shared: SharedDeferredAsset
            if let reused = liveStore?.reusable(for: card.name, sha256: card.sha, count: card.count) {
                shared = reused
            } else if let bytes = live?.verifiedBytes(card.name, digest: card.sha, count: card.count) {
                shared = SharedDeferredAsset(sha256: card.sha, count: card.count, isTexture: card.name.hasSuffix(".tex"), preloaded: bytes)
            } else {
                shared = SharedDeferredAsset(sha256: card.sha, count: card.count, isTexture: card.name.hasSuffix(".tex"))
            }
            entries[card.name] = DeferredAssetStore.Entry(url: card.url, shared: shared)
        }
        return DeferredAssetStore(pool: activeFetchPool(), entries: entries)
    }

    /// An error's first line as the pill has room for it: a leading file's
    /// directory dropped, so the line and what is wrong there are what show.
    static func brief(_ error: String) -> String {
        guard let line = error.split(whereSeparator: \.isNewline).first.map(String.init) else { return "the save did not build" }
        guard line.hasPrefix("/"), let colon = line.firstIndex(of: ":"), let slash = line[..<colon].lastIndex(of: "/") else { return line }
        return String(line[line.index(after: slash)...])
    }

    fileprivate static func hex(_ digest: SHA256.Digest) -> String { digest.map { String(format: "%02x", $0) }.joined() }
    private static func hash(_ data: Data) -> String { hex(SHA256.hash(data: data)) }
    /// JSON.stringify escaping, without Foundation's optional slash escaping.
    /// Names sort by UTF-8 bytes, matching the server's canonical manifest.
    private static func quote(_ value: String) -> String {
        var result = "\""
        for scalar in value.unicodeScalars {
            switch scalar.value {
            case 34: result += "\\\""
            case 92: result += "\\\\"
            case 8: result += "\\b"
            case 9: result += "\\t"
            case 10: result += "\\n"
            case 12: result += "\\f"
            case 13: result += "\\r"
            case 0..<32: result += String(format: "\\u%04x", scalar.value)
            default: result.unicodeScalars.append(scalar)
            }
        }
        return result + "\""
    }

    // MARK: reconnect and ordering (LLP 1023 D3)

    private func subscribe(_ url: URL) {
        stream?.cancel()
        buffer.removeAll()
        // A new stream's nonce comes with its hello; reports wait for it.
        nonce = nil
        reports.removeAll()
        var request = URLRequest(url: url)
        request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
        let task = activeStreamSession().dataTask(with: request)
        stream = task
        task.resume()
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        guard dataTask === stream, let http = response as? HTTPURLResponse, http.statusCode == 200,
              let url = http.url, PlanURL.sameOrigin(url, page),
              (http.value(forHTTPHeaderField: "Content-Type") ?? "").lowercased().hasPrefix("text/event-stream") else {
            completionHandler(.cancel)
            failed("invalid events response", generation: resolution)
            return
        }
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard dataTask === stream else { return }
        guard data.count <= PlanURL.eventLimit - buffer.count else {
            stream?.cancel()
            failed("events exceeded the \(PlanURL.eventLimit)-byte frame limit", generation: resolution)
            return
        }
        buffer.append(data)
        while let frame = nextFrame() { handle(frame) }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        guard task === stream, let next = request.url, PlanURL.sameOrigin(next, page) else {
            completionHandler(nil)
            return
        }
        completionHandler(request)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        guard task === stream else { return }
        // Its nonce ended with it: no report goes out under it again.
        nonce = nil
        guard !closed else { return }
        if (error as? URLError)?.code == .cancelled { return }
        failed("events disconnected; resolving the current generation", generation: resolution)
    }

    /// The dev server has no unchanged build receipt for this native cohort,
    /// or names another native program. The last good plan keeps
    /// running and no generation is fetched, but the host stays connected and
    /// registered and keeps reconnecting across the server's restarts, so the
    /// generation for its own code, when the server has it again, is taken.
    private func waitForProgram() {
        if terminal == nil {
            terminal = "this host's native program is unavailable or changed — rebuild and relaunch this host (the last good plan is still running)"
            status(terminal!)
        }
        settle()
    }

    /// A resolution with no generation to follow (the app runs it already,
    /// or waits for its program): a design snapshot being fetched is fetched
    /// again, as no generation will sync the design.
    private func settle() {
        let resync = syncing
        beginResolution()
        if resync { syncDesign() }
    }

    /// The dev loop's status, said once a change, and asked again after its
    /// `Retry-After` (1 to 10 s; 2 s preparing, 5 s failed when it names
    /// none), with no backing off: the loop answers at once.
    private func loopSaid(_ said: DevLoopStatus, retry: Double?, generation: UInt64) {
        connectionError = nil
        if devStatus != said {
            devStatus = said
            switch said {
            case .preparing(let message): status("dev loop: \(message)")
            case .failed(let message): status("dev loop failed to start: \(message)")
            }
        }
        pending = nil
        retrySeconds = 1
        let fallback: Double = if case .failed = said { 5 } else { 2 }
        DispatchQueue.main.asyncAfter(deadline: .now() + min(max(retry ?? fallback, 1), 10)) { [weak self] in
            guard let self, !self.closed, self.resolution == generation else { return }
            self.resolveAndBoot()
        }
    }

    /// The dev loop's status over: a plan came, or the loop no longer answers.
    private func loopDone() {
        guard devStatus != nil else { return }
        devStatus = nil
    }

    private func failed(_ message: String, generation: UInt64) {
        loopDone()
        connectionError = PlanURL.brief(message)
        ExactEvents.journal("dev.url.failed", ["url": page.absoluteString, "message": message])
        status(message)
        pending = nil
        let delay = retrySeconds
        retrySeconds = min(retrySeconds * 2, 5)
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
            guard let self, !self.closed, self.resolution == generation else { return }
            self.resolveAndBoot()
        }
    }

    private func nextFrame() -> [String: Any]? {
        guard let range = buffer.range(of: Data("\n\n".utf8)) else { return nil }
        let chunk = buffer.subdata(in: buffer.startIndex..<range.lowerBound)
        buffer.removeSubrange(buffer.startIndex..<range.upperBound)
        guard let text = String(data: chunk, encoding: .utf8) else { return [:] }
        for line in text.split(separator: "\n") where line.hasPrefix("data: ") {
            if let json = try? JSONSerialization.jsonObject(with: Data(line.dropFirst(6).utf8)) as? [String: Any] { return json }
        }
        return [:]
    }

    private func handle(_ frame: [String: Any]) {
        retrySeconds = 1
        if frame["rebuilt"] != nil {
            if let known = adopted, PlanURL.nativeProgram(frame) == known { settle() }
            else { waitForProgram() }
            return
        }
        if let error = frame["error"] as? String {
            refused = PlanURL.brief(error)
            status("dev: \(error)")
            return
        }
        if let kind = frame["kind"] as? String, kind == "forma-batch" || kind == "forma-snapshot" {
            design(frame)
            return
        }
        // The build channel (LLP 1122 D4), development builds only: a command
        // before any generation; a new stream's hello registers again, under
        // the same id.
        if let kind = frame["kind"] as? String, BuildChannel.commands.contains(kind) { if BuildChannel.enabled { channel(frame) }; return }
        if BuildChannel.enabled, frame["hello"] as? Bool == true, let next = frame["nonce"] as? String, next != nonce, next.utf8.count <= 128 {
            nonce = next
            reports.removeAll()
            channel(frame)
        }
        if frame["ready"] as? Bool == false { return }
        guard let revision = PlanURL.revision(frame), observe(revision) else { return }
        // The source is what runs again: a save that was refused has been repaired.
        if currentGeneration() == revision.identity { refused = nil; settle(); return }
        guard pending != revision,
              let path = frame["envelope"] as? String, let url = URL(string: path, relativeTo: page)?.absoluteURL,
              PlanURL.sameOrigin(url, page) else { return }
        let generation = beginResolution()
        pending = revision
        fetchEnvelope(url, subscribe: false, generation: generation, expected: revision)
    }

    // MARK: the live table (LLP 1121 D13, stage 4)

    /// A batch (a notice is one with no tokens) applied on its base; a build
    /// on another design fetches the snapshot. One at a time, in the stream's
    /// order: a frame that arrives while a snapshot is fetched waits for it,
    /// so a snapshot never lands over a newer batch.
    private func design(_ frame: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: frame),
              let text = String(data: data, encoding: .utf8) else { return }
        if syncing { waitingFrames.append(text); return }
        let received = PlanURL.scrubTrace ? Date().timeIntervalSince1970 * 1000 : 0
        let answer = applyDesign(text)
        if answer == "stale" { syncDesign() } else if answer.hasPrefix("refused") { status("live: \(answer)") }
        if PlanURL.scrubTrace, let mark = frame["scrub"] as? [String: Any] { PlanURL.trace(mark, frame, received) }
    }

    /// EXACT_SCRUB_TRACE in the app's environment: a line per scrub frame,
    /// its revision, the first token's value, and when (unix ms) it came off
    /// the stream, was applied, and the main run loop turned after it (its
    /// commit to the render server made), for a bench to join with the
    /// gestures it sent.
    static let scrubTrace = ProcessInfo.processInfo.environment["EXACT_SCRUB_TRACE"] != nil
    private static func trace(_ mark: [String: Any], _ frame: [String: Any], _ received: Double) {
        let applied = Date().timeIntervalSince1970 * 1000
        let value = ((frame["tokens"] as? [[String: Any]])?.first?["value"] as? String) ?? ""
        let rev = mark["rev"] as? Int ?? -1
        DispatchQueue.main.async {
            let turned = Date().timeIntervalSince1970 * 1000
            print("exact scrub: rev \(rev) received \(received) applied \(applied) turned \(turned) value \(value)")
        }
    }

    private var syncing = false
    private var waitingFrames: [String] = []

    /// The design the server's builds run, when it is not the plan's own.
    func syncDesign() {
        guard !closed, !syncing, let url = URL(string: "/__dev/design", relativeTo: page)?.absoluteURL else { return }
        syncing = true
        var request = URLRequest(url: url)
        request.setValue("no-cache", forHTTPHeaderField: "Cache-Control")
        fetch(request, limit: PlanURL.planLimit, generation: resolution) { [weak self] result in
            guard let self else { return }
            self.syncing = false
            if case let .success((data, response)) = result, response.statusCode == 200, let text = String(data: data, encoding: .utf8) {
                let answer = self.applyDesign(text)
                if answer != "applied" { self.status("live: the snapshot was \(answer)") }
            }
            let frames = self.waitingFrames
            self.waitingFrames.removeAll()
            for text in frames {
                if self.syncing { self.waitingFrames.append(text); continue }
                if self.applyDesign(text) == "stale" { self.syncDesign() }
            }
        }
    }

    // MARK: the build channel (LLP 1122 D4)

    /// The nonce the stream's hello gave, which every report carries; nil
    /// once that stream ends.
    private(set) var nonce: String?
    /// The nonce a register succeeded on: no other report goes before it.
    private var registered: String?
    private var reports: [(nonce: String, body: [String: Any])] = []
    private var reporting: (id: UUID, handle: BoundedFetchPool.Handle)?
    /// Before a dev generation commits, report the embedded or cached plan
    /// that actually booted. Its digest must not deduplicate a whole generation.
    var plan: String? { currentGeneration() ?? runningPlan() }

    /// A `POST /__dev/report` with the nonce, and the plan for a register or
    /// a status: one at a time, in order, at most 16 waiting, on the page's
    /// origin. None before a hello; one whose nonce is no longer the
    /// stream's, or that would go before its register succeeded, is dropped.
    func report(_ body: [String: Any]) {
        guard BuildChannel.enabled, let nonce, reports.count < 16 else { return }
        var body = body
        if body["plan"] == nil, body["kind"] as? String == "register" || body["kind"] as? String == "status" { body["plan"] = plan ?? NSNull() }
        reports.append((nonce, body))
        sendReport()
    }

    private func sendReport() {
        guard reporting == nil, !closed, let url = URL(string: "/__dev/report", relativeTo: page)?.absoluteURL else { return }
        while let next = reports.first, next.nonce != nonce || (next.body["kind"] as? String != "register" && registered != next.nonce) { reports.removeFirst() }
        guard let first = reports.first else { return }
        let (sent, body) = (first.nonce, first.body)
        reports.removeFirst()
        var payload = body
        payload["nonce"] = sent
        guard let data = try? JSONSerialization.data(withJSONObject: payload) else { sendReport(); return }
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = data
        let register = body["kind"] as? String == "register"
        let id = UUID()
        // Its own rung: a new generation's `beginResolution` does not cancel it.
        let handle = activeFetchPool().start(request, limit: 4096) { [weak self] result in
            DispatchQueue.main.async {
                guard let self, !self.closed, self.reporting?.id == id else { return }
                self.reporting = nil
                switch result {
                case let .success((_, response)) where response.statusCode < 300:
                    if register { self.registered = sent }
                case let .success((data, response)):
                    self.status("build channel: report refused (\(response.statusCode)): \(String(decoding: data, as: UTF8.self))")
                case let .failure(failure): self.status("build channel: report failed: \(failure.message)")
                }
                self.sendReport()
            }
        }
        reporting = (id, handle)
    }

    private func status(_ message: String) { log(message) }
}
