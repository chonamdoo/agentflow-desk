@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
import Foundation
import XCTest

private final class StubFileViewerDataSource: FileViewerDataSource, @unchecked Sendable {
    var metaHandler: @Sendable (String, String) async throws -> FileMetaResponse
    var previewHandler: @Sendable (String, String) async throws -> FileViewerPreviewPayload
    var rawHandler: @Sendable (String, String, String?, String?) async throws -> FileViewerRawPayload
    var galleryHandler: @Sendable (String, String) async throws -> GalleryResponse

    init(
        metaHandler: @escaping @Sendable (String, String) async throws -> FileMetaResponse,
        previewHandler: @escaping @Sendable (String, String) async throws -> FileViewerPreviewPayload = { _, _ in
            FileViewerPreviewPayload(body: "", etag: nil, contentType: "text/html")
        },
        rawHandler: @escaping @Sendable (String, String, String?, String?) async throws -> FileViewerRawPayload = { _, _, _, _ in
            FileViewerRawPayload(data: Data(), etag: nil, contentType: "text/plain")
        },
        galleryHandler: @escaping @Sendable (String, String) async throws -> GalleryResponse = { _, dir in
            GalleryResponse(dir: dir, items: [], truncated: false)
        }
    ) {
        self.metaHandler = metaHandler
        self.previewHandler = previewHandler
        self.rawHandler = rawHandler
        self.galleryHandler = galleryHandler
    }

    func fetchMeta(projectId: String, path: String) async throws -> FileMetaResponse {
        try await metaHandler(projectId, path)
    }

    func fetchPreview(projectId: String, path: String) async throws -> FileViewerPreviewPayload {
        try await previewHandler(projectId, path)
    }

    func fetchRaw(
        projectId: String,
        path: String,
        expectedEtag: String?,
        byteRange: String?
    ) async throws -> FileViewerRawPayload {
        try await rawHandler(projectId, path, expectedEtag, byteRange)
    }

    func fetchGallery(projectId: String, dir: String) async throws -> GalleryResponse {
        try await galleryHandler(projectId, dir)
    }
}

private final class StubFileViewerURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: (@Sendable (URLRequest) -> (Int, [String: String], Data))?
    nonisolated(unsafe) private static var recordedRequests: [URLRequest] = []

    static func install(_ newHandler: @escaping @Sendable (URLRequest) -> (Int, [String: String], Data)) {
        lock.withLock {
            handler = newHandler
            recordedRequests = []
        }
    }

    static var requests: [URLRequest] {
        lock.withLock { recordedRequests }
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let currentHandler = Self.lock.withLock { () -> (@Sendable (URLRequest) -> (Int, [String: String], Data))? in
            Self.recordedRequests.append(request)
            return Self.handler
        }
        guard let currentHandler else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        let (status, headers, body) = currentHandler(request)
        let response = HTTPURLResponse(
            url: request.url ?? URL(string: "http://127.0.0.1:8080")!,
            statusCode: status,
            httpVersion: "HTTP/1.1",
            headerFields: headers
        )!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: body)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

private final class InMemoryTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws {
        lock.withLock { tokens[key] = token }
    }

    func loadToken(forKey key: String) -> String? {
        lock.withLock { tokens[key] }
    }

    func deleteToken(forKey key: String) {
        _ = lock.withLock { tokens.removeValue(forKey: key) }
    }
}

private final class ExecutableTestBox: @unchecked Sendable {
    private let lock = NSLock()
    private var etagValue = "\"exec-v1\""
    private var fetchCount = 0

    func currentEtag() -> String {
        lock.withLock { etagValue }
    }

    func setEtag(_ next: String) {
        lock.withLock { etagValue = next }
    }

    func recordRawFetch() -> String {
        lock.withLock {
            fetchCount += 1
            return etagValue
        }
    }

    func rawFetchCount() -> Int {
        lock.withLock { fetchCount }
    }
}

final class FileViewerTests: XCTestCase {
    private func makeIsolatedBaseDir() -> URL {
        FileManager.default.temporaryDirectory
            .appendingPathComponent("af-fv-test-\(UUID().uuidString)", isDirectory: true)
    }

    func testDecodeFileMetaAllViewerKinds() throws {
        let decoder = JSONDecoder()
        for kind in ViewerKind.allCases {
            let json = """
            {
              "exists": true,
              "path": "docs/sample.\(kind.rawValue)",
              "name": "sample.\(kind.rawValue)",
              "sizeBytes": 2048,
              "etag": "\\"abc123\\"",
              "viewerKind": "\(kind.rawValue)",
              "mimeType": "application/octet-stream",
              "isExecutable": \(kind == .executable ? "true" : "false"),
              "previewable": \(kind == .executable || kind == .binary ? "false" : "true"),
              "maxPreviewBytes": 1048576
            }
            """
            let meta = try decoder.decode(FileMetaResponse.self, from: Data(json.utf8))
            XCTAssertTrue(meta.exists)
            XCTAssertEqual(meta.viewerKind, kind)
            XCTAssertEqual(meta.sizeBytes, 2048)
            XCTAssertEqual(meta.isExecutable, kind == .executable)
            XCTAssertEqual(meta.etag, "\"abc123\"")
        }
    }

    func testDecodeGalleryResponse() throws {
        let json = """
        {
          "dir": "assets/images",
          "items": [
            {
              "index": 0,
              "path": "assets/images/7-7.jpg",
              "name": "7-7.jpg",
              "sizeBytes": 4096,
              "etag": "\\"etag-1\\"",
              "viewerKind": "image",
              "mimeType": "image/jpeg",
              "isExecutable": false,
              "previewable": true,
              "maxPreviewBytes": 20971520
            },
            {
              "index": 1,
              "path": "assets/images/7-9.png",
              "name": "7-9.png",
              "sizeBytes": 8192,
              "etag": "\\"etag-2\\"",
              "viewerKind": "image",
              "mimeType": "image/png",
              "isExecutable": false,
              "previewable": true,
              "maxPreviewBytes": 20971520
            }
          ],
          "truncated": true
        }
        """
        let gallery = try JSONDecoder().decode(GalleryResponse.self, from: Data(json.utf8))
        XCTAssertEqual(gallery.dir, "assets/images")
        XCTAssertTrue(gallery.truncated)
        XCTAssertEqual(gallery.items.count, 2)
        XCTAssertEqual(gallery.items[0].index, 0)
        XCTAssertEqual(gallery.items[1].name, "7-9.png")
        XCTAssertEqual(gallery.items[1].viewerKind, .image)
    }

    func testCsvParserRfc4180AndFormulaLiteralAndLimits() {
        let csv = "\u{FEFF}name,note,formula\r\n\"Kim, Min\",\"line1\r\nline2\",\"=SUM(A1:A2)\"\r\n\"Quote \"\"hi\"\"\",plain,+123\r\n"
        let result = FileViewerCsvParser.parse(csv)
        guard case .table(let headers, let rows) = result else {
            return XCTFail("Expected CSV table")
        }
        XCTAssertEqual(headers, ["name", "note", "formula"])
        XCTAssertEqual(rows.count, 2)
        XCTAssertEqual(rows[0][0], "Kim, Min")
        XCTAssertEqual(rows[0][1], "line1\nline2")
        XCTAssertEqual(rows[0][2], "=SUM(A1:A2)")
        XCTAssertEqual(rows[1][0], "Quote \"hi\"")
        XCTAssertEqual(rows[1][2], "+123")

        let wideRow = (0..<205).map { "c\($0)" }.joined(separator: ",")
        if case .exceededLimit = FileViewerCsvParser.parse(wideRow) {
        } else {
            XCTFail("Expected column limit error")
        }

        let tooManyCells = "a,b,c\n1,2,3\n4,5,6\n"
        if case .exceededLimit = FileViewerCsvParser.parse(tooManyCells, maxTotalCells: 5) {
        } else {
            XCTFail("Expected cell limit error")
        }
    }

    func testJsonParserPreservesDuplicateKeysLargeIntsTableAndLimits() {
        let json = """
        [
          {"id": 9007199254740993, "name": "alpha"},
          {"id": 9007199254740994, "name": "beta"}
        ]
        """
        guard case .parsed(let root, let table) = FileViewerJsonParser.parse(json) else {
            return XCTFail("Expected parsed JSON")
        }
        guard case .array(let items) = root,
              case .object(let firstEntries) = items[0],
              case .number(let literal) = firstEntries[0].value else {
            return XCTFail("Expected object array")
        }
        XCTAssertEqual(literal, "9007199254740993")
        XCTAssertEqual(table?.columns, ["id", "name"])
        XCTAssertEqual(table?.rows[1], ["9007199254740994", "beta"])

        let duplicateKeys = "{\"k\": 1, \"k\": 2}"
        guard case .parsed(let dupRoot, _) = FileViewerJsonParser.parse(duplicateKeys),
              case .object(let entries) = dupRoot else {
            return XCTFail("Expected object with duplicate keys")
        }
        XCTAssertEqual(entries.count, 2)

        let deep = String(repeating: "[", count: 70) + "0" + String(repeating: "]", count: 70)
        if case .exceededLimit = FileViewerJsonParser.parse(deep) {
        } else {
            XCTFail("Expected depth limit fallback")
        }

        let manyNodes = "[" + (0..<20).map(String.init).joined(separator: ",") + "]"
        if case .exceededLimit = FileViewerJsonParser.parse(manyNodes, maxNodes: 10) {
        } else {
            XCTFail("Expected node limit fallback")
        }
    }

    func testMiddleTruncateFilenamePreservesExtension() {
        XCTAssertEqual(FileViewerTextPolicy.middleTruncateFilename("short.jpg", maxCharacters: 20), "short.jpg")
        let longName = "very-long-screenshot-filename-for-mobile-viewer.jpeg"
        let truncated = FileViewerTextPolicy.middleTruncateFilename(longName, maxCharacters: 24)
        XCTAssertLessThanOrEqual(truncated.count, 24)
        XCTAssertTrue(truncated.hasSuffix(".jpeg"))
        XCTAssertTrue(truncated.contains("…"))

        let noExt = "abcdefghijklmnopqrstuvwxyz1234567890"
        let truncatedNoExt = FileViewerTextPolicy.middleTruncateFilename(noExt, maxCharacters: 14)
        XCTAssertLessThanOrEqual(truncatedNoExt.count, 14)
        XCTAssertTrue(truncatedNoExt.contains("…"))
    }

    func testGalleryNavigationBoundsAndZoomConstraints() {
        XCTAssertEqual(FileViewerGalleryBounds.clampIndex(-1, count: 0), 0)
        XCTAssertEqual(FileViewerGalleryBounds.stepIndex(0, delta: 1, count: 0), 0)
        XCTAssertEqual(FileViewerGalleryBounds.stepIndex(0, delta: 1, count: 1), 0)
        XCTAssertEqual(FileViewerGalleryBounds.stepIndex(0, delta: -1, count: 1), 0)

        XCTAssertEqual(FileViewerGalleryBounds.stepIndex(0, delta: -1, count: 3), 0)
        XCTAssertEqual(FileViewerGalleryBounds.stepIndex(0, delta: 1, count: 3), 1)
        XCTAssertEqual(FileViewerGalleryBounds.stepIndex(2, delta: 1, count: 3), 2)

        XCTAssertEqual(FileViewerGalleryBounds.clampZoom(0.2), 1.0)
        XCTAssertEqual(FileViewerGalleryBounds.clampZoom(12.0), 8.0)
        XCTAssertEqual(FileViewerGalleryBounds.clampZoom(.nan), 1.0)
        XCTAssertEqual(FileViewerGalleryBounds.toggleDoubleTapZoom(1.0), 2.0)
        XCTAssertEqual(FileViewerGalleryBounds.toggleDoubleTapZoom(2.0), 1.0)

        XCTAssertFalse(FileViewerGalleryBounds.canSwipeSlide(zoomScale: 2.0, horizontalDrag: -200, verticalDrag: 0, viewportWidth: 400))
        XCTAssertFalse(FileViewerGalleryBounds.canSwipeSlide(zoomScale: 1.0, horizontalDrag: -40, verticalDrag: 0, viewportWidth: 400))
        XCTAssertFalse(FileViewerGalleryBounds.canSwipeSlide(zoomScale: 1.0, horizontalDrag: -120, verticalDrag: 100, viewportWidth: 400))
        XCTAssertTrue(FileViewerGalleryBounds.canSwipeSlide(zoomScale: 1.0, horizontalDrag: -120, verticalDrag: 10, viewportWidth: 400))

        XCTAssertEqual(
            FileViewerGalleryBounds.indicatorText(filename: "7-7.jpg", index: 0, count: 2),
            "7-7.jpg (1/2)"
        )
    }

    @MainActor
    func testGenerationStalenessGuardDropsSlowResponse() async {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let slowSource = StubFileViewerDataSource(
            metaHandler: { _, path in
                if path == "a.txt" {
                    try? await Task.sleep(nanoseconds: 120_000_000)
                }
                return FileMetaResponse(
                    exists: true,
                    path: path,
                    name: path,
                    sizeBytes: 10,
                    etag: "\"etag-\(path)\"",
                    viewerKind: .code,
                    mimeType: "text/plain",
                    isExecutable: false,
                    previewable: true,
                    maxPreviewBytes: 1024
                )
            },
            rawHandler: { _, path, _, _ in
                if path == "a.txt" {
                    try? await Task.sleep(nanoseconds: 120_000_000)
                }
                return FileViewerRawPayload(data: Data("content-\(path)".utf8), etag: "\"etag-\(path)\"", contentType: "text/plain")
            }
        )

        let vm = FileViewerViewModel(
            dataSource: slowSource,
            tempManager: FileViewerTempFileManager(baseDirectory: baseDir)
        )
        async let openA: Void = vm.openFile(projectId: "p1", path: "a.txt")
        try? await Task.sleep(nanoseconds: 20_000_000)
        await vm.openFile(projectId: "p1", path: "b.txt")
        await openA

        XCTAssertEqual(vm.selectedPath, "b.txt")
        XCTAssertEqual(vm.phase, .ready(.text("content-b.txt")))
    }

    @MainActor
    func testForbiddenWipesPreviewAndTempFiles() async throws {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let tempManager = FileViewerTempFileManager(baseDirectory: baseDir)
        let pdfBytes = Data("%PDF-1.4 sample".utf8)
        let source = StubFileViewerDataSource(
            metaHandler: { _, path in
                if path == "secret.pdf" {
                    throw FileViewerError(kind: .forbidden, code: "forbidden", message: "이 파일을 볼 권한이 없어요")
                }
                return FileMetaResponse(
                    exists: true,
                    path: path,
                    name: path,
                    sizeBytes: UInt64(pdfBytes.count),
                    etag: "\"pdf-1\"",
                    viewerKind: .pdf,
                    mimeType: "application/pdf",
                    isExecutable: false,
                    previewable: true,
                    maxPreviewBytes: 1024
                )
            },
            rawHandler: { _, _, _, _ in
                FileViewerRawPayload(data: pdfBytes, etag: "\"pdf-1\"", contentType: "application/pdf")
            }
        )

        let vm = FileViewerViewModel(dataSource: source, tempManager: tempManager)
        await vm.openFile(projectId: "p1", path: "report.pdf")
        guard case .ready(.pdf(let previewURL, _)) = vm.phase else {
            return XCTFail("Expected loaded PDF")
        }
        XCTAssertTrue(FileManager.default.fileExists(atPath: previewURL.path))

        await vm.openFile(projectId: "p1", path: "secret.pdf")
        XCTAssertEqual(vm.phase, .forbidden)
        XCTAssertNil(vm.meta)
        XCTAssertNil(tempManager.currentPreviewFileURL)
        XCTAssertFalse(FileManager.default.fileExists(atPath: previewURL.path))
    }

    @MainActor
    func testEtagConflictPromptsReload() async {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let source = StubFileViewerDataSource(
            metaHandler: { _, path in
                FileMetaResponse(
                    exists: true,
                    path: path,
                    name: path,
                    sizeBytes: 5,
                    etag: "\"new-etag\"",
                    viewerKind: .code,
                    mimeType: "text/plain",
                    isExecutable: false,
                    previewable: true,
                    maxPreviewBytes: 1024
                )
            },
            rawHandler: { _, _, _, _ in
                throw FileViewerError(kind: .changed, code: "preview_changed", message: "파일이 바뀌었어요. 다시 열어 주세요")
            }
        )

        let vm = FileViewerViewModel(
            dataSource: source,
            tempManager: FileViewerTempFileManager(baseDirectory: baseDir)
        )
        await vm.openFile(projectId: "p1", path: "doc.txt", expectedEtag: "\"old-etag\"")
        guard case .changed = vm.phase else {
            return XCTFail("Expected changed reload state")
        }
    }

    @MainActor
    func testExecutableGateRequiresPerPathAndEtagConfirmation() async {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let box = ExecutableTestBox()

        let source = StubFileViewerDataSource(
            metaHandler: { _, path in
                FileMetaResponse(
                    exists: true,
                    path: path,
                    name: "run.sh",
                    sizeBytes: 12,
                    etag: box.currentEtag(),
                    viewerKind: .executable,
                    mimeType: "text/x-shellscript",
                    isExecutable: true,
                    previewable: false,
                    maxPreviewBytes: 0
                )
            },
            rawHandler: { _, _, _, _ in
                let etag = box.recordRawFetch()
                return FileViewerRawPayload(data: Data("#!/bin/sh\necho hi".utf8), etag: etag, contentType: "text/plain")
            }
        )

        let vm = FileViewerViewModel(
            dataSource: source,
            tempManager: FileViewerTempFileManager(baseDirectory: baseDir)
        )
        await vm.openFile(projectId: "p1", path: "run.sh")
        guard case .executableGate = vm.phase else {
            return XCTFail("Expected executable warning gate")
        }
        XCTAssertEqual(box.rawFetchCount(), 0)
        XCTAssertNil(vm.createExportCopy(allowExport: true))

        await vm.confirmExecutableContentView(projectId: "p1")
        XCTAssertEqual(vm.phase, .ready(.executableText("#!/bin/sh\necho hi")))
        XCTAssertEqual(box.rawFetchCount(), 1)

        box.setEtag("\"exec-v2\"")
        await vm.openFile(projectId: "p1", path: "run.sh")
        guard case .executableGate = vm.phase else {
            return XCTFail("Expected gate again after ETag changed")
        }
        XCTAssertEqual(box.rawFetchCount(), 1)
    }

    func testTempFileManagerIsolationPermissionsAndSweep() throws {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let staleDir = baseDir
            .appendingPathComponent("previews", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: staleDir, withIntermediateDirectories: true)
        let staleFile = staleDir.appendingPathComponent("stale.pdf")
        try Data("stale".utf8).write(to: staleFile)

        let manager = FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: true)
        XCTAssertFalse(FileManager.default.fileExists(atPath: staleDir.path))

        let previewURL = try manager.writePreviewFile(data: Data("pdf-data".utf8), filename: "../evil/report.pdf")
        XCTAssertTrue(FileManager.default.fileExists(atPath: previewURL.path))
        XCTAssertEqual(previewURL.lastPathComponent, "report.pdf")
        let resourceValues = try previewURL.resourceValues(forKeys: [.isExcludedFromBackupKey])
        XCTAssertEqual(resourceValues.isExcludedFromBackup, true)
        let attrs = try FileManager.default.attributesOfItem(atPath: previewURL.path)
        XCTAssertEqual((attrs[.posixPermissions] as? NSNumber)?.intValue, 0o600)

        let exportURL = try manager.createExportCopy(data: Data("pdf-data".utf8), filename: "report.pdf")
        XCTAssertNotEqual(exportURL.deletingLastPathComponent(), previewURL.deletingLastPathComponent())

        manager.cleanupPreview()
        XCTAssertFalse(FileManager.default.fileExists(atPath: previewURL.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: exportURL.path))

        manager.cleanupExportCopy(exportURL)
        XCTAssertFalse(FileManager.default.fileExists(atPath: exportURL.path))
    }

    func testClientUsesAuthorizationHeaderNeverQueryTokenAndMapsStatuses() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [StubFileViewerURLProtocol.self]
        let session = URLSession(configuration: config)
        let apiClient = AgentFlowAPIClient(session: session)
        let tokenStore = InMemoryTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "host-1",
            label: "Local Desk",
            baseURL: URL(string: "http://127.0.0.1:8080")!,
            scope: .standard
        )
        try await profileStore.saveProfile(profile, bearerToken: "secret-bearer-token")
        _ = try await profileStore.selectProfile(id: profile.id)

        let client = LiveFileViewerClient(apiClient: apiClient, profileStore: profileStore)
        let metaPayload = """
        {"exists":true,"path":"a.md","name":"a.md","sizeBytes":12,"etag":"\\"e1\\"","viewerKind":"markdown","mimeType":"text/markdown","isExecutable":false,"previewable":true,"maxPreviewBytes":1048576}
        """
        StubFileViewerURLProtocol.install { _ in
            (200, ["Content-Type": "application/json", "ETag": "\"e1\""], Data(metaPayload.utf8))
        }
        let meta = try await client.fetchMeta(projectId: "proj-1", path: "a.md")
        XCTAssertEqual(meta.viewerKind, .markdown)
        let captured = try XCTUnwrap(StubFileViewerURLProtocol.requests.first)
        XCTAssertEqual(captured.value(forHTTPHeaderField: "Authorization"), "Bearer secret-bearer-token")
        XCTAssertFalse(captured.url?.absoluteString.contains("secret-bearer-token") ?? true)
        XCTAssertEqual(captured.url?.path, "/api/projects/proj-1/files/meta")

        StubFileViewerURLProtocol.install { _ in
            (403, ["Content-Type": "application/json"], Data("{\"error\":{\"code\":\"forbidden\",\"message\":\"denied\"}}".utf8))
        }
        do {
            _ = try await client.fetchMeta(projectId: "proj-1", path: "secret.env")
            XCTFail("Expected forbidden error")
        } catch let error as FileViewerError {
            XCTAssertEqual(error.kind, .forbidden)
        }

        StubFileViewerURLProtocol.install { _ in
            (200, ["Content-Type": "text/plain", "ETag": "\"e2\""], Data("hello".utf8))
        }
        do {
            _ = try await client.fetchRaw(projectId: "proj-1", path: "a.md", expectedEtag: "\"e1\"")
            XCTFail("Expected ETag mismatch error")
        } catch let error as FileViewerError {
            XCTAssertEqual(error.kind, .changed)
        }
    }

    func testContentRuleListHasZeroAlternationAndSeparateSchemeRules() throws {
        XCTAssertFalse(staticHtmlBlockRulesJSON.contains("|"))
        let data = try XCTUnwrap(staticHtmlBlockRulesJSON.data(using: .utf8))
        let rules = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [[String: Any]])
        let filters = rules.compactMap { ($0["trigger"] as? [String: Any])?["url-filter"] as? String }
        XCTAssertTrue(filters.contains("^https?:"))
        XCTAssertTrue(filters.contains("^wss?:"))
        XCTAssertTrue(filters.contains("^ftp:"))
        XCTAssertTrue(filters.contains("^file:"))
        for filter in filters {
            XCTAssertFalse(filter.contains("|"))
        }
    }

    @MainActor
    func testStaticHtmlSvgSourceOnlyExecutableGateAndTruncatedExportBlock() async {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let vm = FileViewerViewModel(
            dataSource: nil,
            tempManager: FileViewerTempFileManager(baseDirectory: baseDir)
        )
        let html = "<html><script>alert(1)</script><body>hi</body></html>"
        vm.setStaticContent(title: "index.html", path: "index.html", content: html, viewerKind: .html)
        XCTAssertEqual(vm.phase, .ready(.text(html)))
        XCTAssertEqual(vm.contentMode, .source)

        let svg = "<svg onload=\"alert(1)\"></svg>"
        vm.setStaticContent(title: "icon.svg", path: "icon.svg", content: svg, viewerKind: .svg)
        XCTAssertEqual(vm.phase, .ready(.text(svg)))
        XCTAssertEqual(vm.contentMode, .source)
        XCTAssertFalse(ViewerKind.svg.isLightboxEligible)
        XCTAssertTrue(ViewerKind.image.isLightboxEligible)

        vm.setStaticContent(
            title: "truncated.md",
            path: "truncated.md",
            content: "# Partial",
            viewerKind: .markdown,
            isTruncated: true
        )
        XCTAssertNil(vm.createExportCopy(allowExport: true))

        vm.setStaticContent(
            title: "run.sh",
            path: "run.sh",
            content: "#!/bin/sh\necho ok",
            viewerKind: .executable,
            etag: "exec-static-1",
            isExecutable: true
        )
        guard case .executableGate = vm.phase else {
            return XCTFail("Expected static executable gate")
        }
        await vm.confirmExecutableContentView(projectId: nil)
        XCTAssertEqual(vm.phase, .ready(.executableText("#!/bin/sh\necho ok")))

        let oversizedText = String(repeating: "a", count: FileViewerViewModel.maxExecutablePreviewBytes + 1)
        vm.setStaticContent(
            title: "huge.sh",
            path: "huge.sh",
            content: oversizedText,
            viewerKind: .executable,
            etag: "exec-static-huge",
            isExecutable: true
        )
        guard case .executableGate = vm.phase else {
            return XCTFail("Expected static oversized executable gate")
        }
        await vm.confirmExecutableContentView(projectId: nil)
        guard case .failed(let hugeErr) = vm.phase else {
            return XCTFail("Expected oversized executable to stay metadata-only")
        }
        XCTAssertEqual(hugeErr.kind, .tooLarge)
        XCTAssertNotNil(vm.meta)

        let box = ExecutableTestBox()
        let rawSource = StubFileViewerDataSource(
            metaHandler: { _, path in
                if path == "big.sh" {
                    return FileMetaResponse(
                        exists: true,
                        path: path,
                        name: "big.sh",
                        sizeBytes: UInt64(FileViewerViewModel.maxExecutablePreviewBytes + 10),
                        etag: "\"big-1\"",
                        viewerKind: .executable,
                        mimeType: "text/x-shellscript",
                        isExecutable: true,
                        previewable: false,
                        maxPreviewBytes: 0
                    )
                }
                return FileMetaResponse(
                    exists: true,
                    path: path,
                    name: "nul.sh",
                    sizeBytes: 8,
                    etag: "\"nul-1\"",
                    viewerKind: .executable,
                    mimeType: "text/x-shellscript",
                    isExecutable: true,
                    previewable: false,
                    maxPreviewBytes: 0
                )
            },
            rawHandler: { _, path, _, _ in
                _ = box.recordRawFetch()
                if path == "nul.sh" {
                    return FileViewerRawPayload(data: Data([0x23, 0x21, 0x00, 0x61]), etag: "\"nul-1\"", contentType: "application/octet-stream")
                }
                return FileViewerRawPayload(data: Data("ok".utf8), etag: "\"big-1\"", contentType: "text/plain")
            }
        )
        let vm2 = FileViewerViewModel(
            dataSource: rawSource,
            tempManager: FileViewerTempFileManager(baseDirectory: baseDir)
        )
        await vm2.openFile(projectId: "p1", path: "big.sh")
        await vm2.confirmExecutableContentView(projectId: "p1")
        XCTAssertEqual(box.rawFetchCount(), 0)
        guard case .failed(let bigErr) = vm2.phase else {
            return XCTFail("Expected >1 MiB executable refusal")
        }
        XCTAssertEqual(bigErr.kind, .tooLarge)

        await vm2.openFile(projectId: "p1", path: "nul.sh")
        await vm2.confirmExecutableContentView(projectId: "p1")
        XCTAssertEqual(box.rawFetchCount(), 1)
        guard case .failed(let nulErr) = vm2.phase else {
            return XCTFail("Expected NUL-byte executable refusal")
        }
        XCTAssertEqual(nulErr.kind, .unsupported)
        XCTAssertNotNil(vm2.meta)
    }

    @MainActor
    func testUnauthorizedAnd401PassthroughWipeStateIntoForbidden() async throws {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [StubFileViewerURLProtocol.self]
        let session = URLSession(configuration: config)
        let apiClient = AgentFlowAPIClient(session: session)
        let tokenStore = InMemoryTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "host-401",
            label: "Local Desk",
            baseURL: URL(string: "http://127.0.0.1:8080")!,
            scope: .standard
        )
        try await profileStore.saveProfile(profile, bearerToken: "secret-token")
        _ = try await profileStore.selectProfile(id: profile.id)
        let client = LiveFileViewerClient(apiClient: apiClient, profileStore: profileStore)

        StubFileViewerURLProtocol.install { _ in
            (401, ["Content-Type": "application/json"], Data("{\"error\":{\"code\":\"unauthorized\",\"message\":\"expired\"}}".utf8))
        }
        do {
            _ = try await client.fetchMeta(projectId: "proj-1", path: "a.md")
            XCTFail("Expected FileViewerError.forbidden on 401")
        } catch let error as FileViewerError {
            XCTAssertEqual(error.kind, .forbidden)
        }

        let source = StubFileViewerDataSource(
            metaHandler: { _, path in
                if path == "auth-lost.txt" {
                    throw DomainError.unauthorized
                }
                return FileMetaResponse(
                    exists: true,
                    path: path,
                    name: path,
                    sizeBytes: 5,
                    etag: "\"ok-1\"",
                    viewerKind: .code,
                    mimeType: "text/plain",
                    isExecutable: false,
                    previewable: true,
                    maxPreviewBytes: 1024
                )
            },
            rawHandler: { _, _, _, _ in
                FileViewerRawPayload(data: Data("hello".utf8), etag: "\"ok-1\"", contentType: "text/plain")
            },
            galleryHandler: { _, dir in
                GalleryResponse(
                    dir: dir,
                    items: [
                        GalleryItem(
                            index: 0,
                            path: "ok.txt",
                            name: "ok.txt",
                            sizeBytes: 5,
                            etag: "\"ok-1\"",
                            viewerKind: .code,
                            mimeType: "text/plain",
                            isExecutable: false,
                            previewable: true,
                            maxPreviewBytes: 1024
                        )
                    ],
                    truncated: false
                )
            }
        )
        let vm = FileViewerViewModel(
            dataSource: source,
            tempManager: FileViewerTempFileManager(baseDirectory: baseDir)
        )
        await vm.loadGallery(projectId: "p1", dir: "")
        await vm.openFile(projectId: "p1", path: "ok.txt")
        XCTAssertNotNil(vm.meta)
        XCTAssertNotNil(vm.gallery)

        await vm.openFile(projectId: "p1", path: "auth-lost.txt")
        XCTAssertEqual(vm.phase, .forbidden)
        XCTAssertNil(vm.meta)
        XCTAssertNil(vm.gallery)
    }

    @MainActor
    func testStrictStrongEtagAndPreviewMismatchCheck() async {
        XCTAssertTrue(FileViewerTextPolicy.etagsMatch("\"abc\"", "\"abc\""))
        XCTAssertFalse(FileViewerTextPolicy.etagsMatch("W/\"abc\"", "\"abc\""))
        XCTAssertFalse(FileViewerTextPolicy.etagsMatch("\"abc\"", "W/\"abc\""))
        XCTAssertFalse(FileViewerTextPolicy.etagsMatch("W/\"abc\"", "W/\"abc\""))

        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let box = ExecutableTestBox()
        let source = StubFileViewerDataSource(
            metaHandler: { _, path in
                FileMetaResponse(
                    exists: true,
                    path: path,
                    name: "page.html",
                    sizeBytes: 16,
                    etag: "\"meta-v1\"",
                    viewerKind: .html,
                    mimeType: "text/html",
                    isExecutable: false,
                    previewable: true,
                    maxPreviewBytes: 1024
                )
            },
            previewHandler: { _, _ in
                FileViewerPreviewPayload(body: "<p>stale</p>", etag: "\"preview-v2\"", contentType: "text/html")
            },
            rawHandler: { _, _, _, _ in
                _ = box.recordRawFetch()
                return FileViewerRawPayload(data: Data("<p>raw</p>".utf8), etag: "\"meta-v1\"", contentType: "text/html")
            }
        )
        let vm = FileViewerViewModel(
            dataSource: source,
            tempManager: FileViewerTempFileManager(baseDirectory: baseDir)
        )
        await vm.openFile(projectId: "p1", path: "page.html")
        guard case .changed = vm.phase else {
            return XCTFail("Expected .changed on preview.etag mismatch")
        }
        XCTAssertEqual(box.rawFetchCount(), 0)
    }

    @MainActor
    func testBinaryLazyFetchOnlyOnExport() async {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let box = ExecutableTestBox()
        let source = StubFileViewerDataSource(
            metaHandler: { _, path in
                FileMetaResponse(
                    exists: true,
                    path: path,
                    name: "archive.bin",
                    sizeBytes: 4,
                    etag: "\"bin-1\"",
                    viewerKind: .binary,
                    mimeType: "application/octet-stream",
                    isExecutable: false,
                    previewable: false,
                    maxPreviewBytes: 0
                )
            },
            rawHandler: { _, _, _, _ in
                _ = box.recordRawFetch()
                return FileViewerRawPayload(data: Data([0xDE, 0xAD, 0xBE, 0xEF]), etag: "\"bin-1\"", contentType: "application/octet-stream")
            }
        )
        let vm = FileViewerViewModel(
            dataSource: source,
            tempManager: FileViewerTempFileManager(baseDirectory: baseDir)
        )
        await vm.openFile(projectId: "p1", path: "archive.bin")
        XCTAssertEqual(vm.phase, .ready(.binary(data: nil)))
        XCTAssertEqual(box.rawFetchCount(), 0)

        let deniedURL = await vm.exportBinaryCopy(allowExport: false)
        XCTAssertNil(deniedURL)
        XCTAssertEqual(box.rawFetchCount(), 0)

        let exportURL = await vm.exportBinaryCopy(allowExport: true)
        XCTAssertNotNil(exportURL)
        XCTAssertEqual(box.rawFetchCount(), 1)
        if let exportURL {
            vm.cleanupExportCopy(exportURL)
        }
    }

    @MainActor
    func testMultiViewerSweepPreservesSiblingAndStaleTaskDoesNotWipeActivePreview() async throws {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let orphanDir = baseDir
            .appendingPathComponent("previews", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: orphanDir, withIntermediateDirectories: true)
        try Data("orphan".utf8).write(to: orphanDir.appendingPathComponent("old.pdf"))

        let managerA = FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
        let liveFileA = try managerA.writePreviewFile(data: Data("live-a".utf8), filename: "a.pdf")

        let managerB = FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: true)
        XCTAssertTrue(FileManager.default.fileExists(atPath: liveFileA.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: orphanDir.path))
        _ = managerB

        let sharedManager = FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
        let slowSource = StubFileViewerDataSource(
            metaHandler: { _, path in
                FileMetaResponse(
                    exists: true,
                    path: path,
                    name: path,
                    sizeBytes: 10,
                    etag: "\"etag-\(path)\"",
                    viewerKind: .pdf,
                    mimeType: "application/pdf",
                    isExecutable: false,
                    previewable: true,
                    maxPreviewBytes: 1024
                )
            },
            rawHandler: { _, path, _, _ in
                if path == "slow.pdf" {
                    try? await Task.sleep(nanoseconds: 120_000_000)
                }
                return FileViewerRawPayload(data: Data("%PDF-\(path)".utf8), etag: "\"etag-\(path)\"", contentType: "application/pdf")
            }
        )
        let vm = FileViewerViewModel(dataSource: slowSource, tempManager: sharedManager)
        async let openSlow: Void = vm.openFile(projectId: "p1", path: "slow.pdf")
        try? await Task.sleep(nanoseconds: 20_000_000)
        await vm.openFile(projectId: "p1", path: "fast.pdf")
        await openSlow

        guard case .ready(.pdf(let activeURL, _)) = vm.phase else {
            return XCTFail("Expected active fast.pdf")
        }
        XCTAssertEqual(activeURL.lastPathComponent, "fast.pdf")
        XCTAssertTrue(FileManager.default.fileExists(atPath: activeURL.path))
    }

    func testCsvPreservesTrailingEmptyQuotedFieldWithoutNewline() {
        let csv = "a,b\n\"\""
        guard case .table(let headers, let rows) = FileViewerCsvParser.parse(csv) else {
            return XCTFail("Expected CSV table")
        }
        XCTAssertEqual(headers, ["a", "b"])
        XCTAssertEqual(rows, [[""]])

        let singleQuotedEmpty = "\"\""
        guard case .table(let singleHeaders, let singleRows) = FileViewerCsvParser.parse(singleQuotedEmpty) else {
            return XCTFail("Expected single CSV header row")
        }
        XCTAssertEqual(singleHeaders, [""])
        XCTAssertEqual(singleRows, [])

        let trailingNewline = "a,b\n"
        guard case .table(let nlHeaders, let nlRows) = FileViewerCsvParser.parse(trailingNewline) else {
            return XCTFail("Expected CSV table with trailing newline")
        }
        XCTAssertEqual(nlHeaders, ["a", "b"])
        XCTAssertEqual(nlRows, [])
    }

    @MainActor
    func testLightboxLateForbiddenOnStaleSlideWipesCacheAndShareState() async throws {
        for status in [401, 403] {
            let baseDir = makeIsolatedBaseDir()
            defer { try? FileManager.default.removeItem(at: baseDir) }

            let tempManager = FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
            let leakedExport = try tempManager.createExportCopy(data: Data("export-b".utf8), filename: "b.png")
            var slideAContinuation: CheckedContinuation<MediaLightboxLoadResult, Error>?
            var forbiddenCallbackCount = 0

            let controller = MediaLightboxController(
                items: [
                    MediaLightboxItem(id: "a.png", filename: "a.png", imageData: nil, mimeType: "image/png", etag: "\"a1\""),
                    MediaLightboxItem(id: "b.png", filename: "b.png", imageData: Data("img-b".utf8), mimeType: "image/png", etag: "\"b1\"")
                ],
                initialIndex: 0,
                loadResult: { item, _ in
                    if item.id == "a.png" {
                        return try await withCheckedThrowingContinuation { continuation in
                            slideAContinuation = continuation
                        }
                    }
                    return MediaLightboxLoadResult(data: Data("img-b".utf8), etag: "\"b1\"", mimeType: "image/png", filename: "b.png")
                },
                allowExport: true,
                tempManager: tempManager,
                onForbidden: {
                    forbiddenCallbackCount += 1
                    tempManager.cleanupAll()
                }
            )
            controller.shareRequest = MediaLightboxController.ExportShareItem(url: leakedExport)

            let loadATask = Task { await controller.loadCurrentItemData() }
            try await Task.sleep(nanoseconds: 20_000_000)

            controller.selectIndex(1)
            XCTAssertEqual(controller.currentItem?.id, "b.png")
            XCTAssertEqual(controller.items[1].imageData, Data("img-b".utf8))
            XCTAssertTrue(FileManager.default.fileExists(atPath: leakedExport.path))

            slideAContinuation?.resume(throwing: FileViewerError.fromHTTPStatus(status, code: "auth_error", message: nil))
            await loadATask.value

            XCTAssertTrue(controller.isForbidden)
            XCTAssertEqual(controller.loadErrorKind, .forbidden)
            XCTAssertEqual(forbiddenCallbackCount, 1)
            XCTAssertTrue(controller.resolvedData.isEmpty)
            XCTAssertTrue(controller.preloadedImages.isEmpty)
            XCTAssertNil(controller.items[1].imageData)
            XCTAssertNil(controller.shareRequest)
            XCTAssertFalse(FileManager.default.fileExists(atPath: leakedExport.path))
            XCTAssertFalse(controller.isLoading)
        }

        let shareBaseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: shareBaseDir) }

        let shareTempManager = FileViewerTempFileManager(baseDirectory: shareBaseDir, sweepStaleOnInit: false)
        let shareExport = try shareTempManager.createExportCopy(data: Data("share-b".utf8), filename: "b.png")
        var shareAContinuation: CheckedContinuation<MediaLightboxLoadResult, Error>?
        var shareForbiddenCount = 0

        let shareController = MediaLightboxController(
            items: [
                MediaLightboxItem(id: "a.png", filename: "a.png", imageData: nil, mimeType: "image/png", etag: "\"a1\""),
                MediaLightboxItem(id: "b.png", filename: "b.png", imageData: Data("img-b".utf8), mimeType: "image/png", etag: "\"b1\"")
            ],
            initialIndex: 0,
            loadResult: { item, _ in
                if item.id == "a.png" {
                    return try await withCheckedThrowingContinuation { continuation in
                        shareAContinuation = continuation
                    }
                }
                return MediaLightboxLoadResult(data: Data("img-b".utf8), etag: "\"b1\"", mimeType: "image/png", filename: "b.png")
            },
            allowExport: true,
            tempManager: shareTempManager,
            onForbidden: {
                shareForbiddenCount += 1
                shareTempManager.cleanupAll()
            }
        )
        shareController.shareRequest = MediaLightboxController.ExportShareItem(url: shareExport)

        let shareTask = Task { await shareController.prepareShare() }
        try await Task.sleep(nanoseconds: 20_000_000)

        shareController.selectIndex(1)
        shareAContinuation?.resume(throwing: DomainError.unauthorized)
        await shareTask.value

        XCTAssertTrue(shareController.isForbidden)
        XCTAssertEqual(shareForbiddenCount, 1)
        XCTAssertTrue(shareController.resolvedData.isEmpty)
        XCTAssertNil(shareController.items[1].imageData)
        XCTAssertNil(shareController.shareRequest)
        XCTAssertFalse(FileManager.default.fileExists(atPath: shareExport.path))
    }

    @MainActor
    func testLightbox412ReloadFetchesFreshMetaWithoutStaleIfMatchAndSucceeds() async throws {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [StubFileViewerURLProtocol.self]
        let session = URLSession(configuration: config)
        let apiClient = AgentFlowAPIClient(session: session)
        let tokenStore = InMemoryTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "host-412",
            label: "Local Desk",
            baseURL: URL(string: "http://127.0.0.1:8080")!,
            scope: .standard
        )
        try await profileStore.saveProfile(profile, bearerToken: "secret-token")
        _ = try await profileStore.selectProfile(id: profile.id)
        let client = LiveFileViewerClient(apiClient: apiClient, profileStore: profileStore)

        let lock = NSLock()
        nonisolated(unsafe) var ifMatchHeaders: [String?] = []
        nonisolated(unsafe) var metaFetchCount = 0
        nonisolated(unsafe) var rawFetchCount = 0
        let freshImageBytes = Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])

        StubFileViewerURLProtocol.install { request in
            let path = request.url?.path ?? ""
            if path.hasSuffix("/meta") {
                lock.withLock { metaFetchCount += 1 }
                let metaJSON = """
                {"exists":true,"path":"img.png","name":"img.png","sizeBytes":\(freshImageBytes.count),"etag":"\\"v2\\"","viewerKind":"image","mimeType":"image/png","isExecutable":false,"previewable":true,"maxPreviewBytes":1048576}
                """
                return (200, ["Content-Type": "application/json", "ETag": "\"v2\""], Data(metaJSON.utf8))
            }
            if path.hasSuffix("/gallery") {
                let galleryJSON = """
                {"dir":"","items":[{"index":0,"path":"img.png","name":"img.png","sizeBytes":\(freshImageBytes.count),"etag":"\\"v1\\"","viewerKind":"image","mimeType":"image/png","isExecutable":false,"previewable":true,"maxPreviewBytes":1048576}],"truncated":false}
                """
                return (200, ["Content-Type": "application/json"], Data(galleryJSON.utf8))
            }
            let ifMatch = request.value(forHTTPHeaderField: "If-Match")
            lock.withLock {
                rawFetchCount += 1
                ifMatchHeaders.append(ifMatch)
            }
            if ifMatch == "\"v1\"" {
                return (412, ["Content-Type": "application/json"], Data("{\"error\":{\"code\":\"precondition_failed\",\"message\":\"changed\"}}".utf8))
            }
            return (200, ["Content-Type": "image/png", "ETag": "\"v2\""], freshImageBytes)
        }

        let vm = FileViewerViewModel(
            dataSource: client,
            tempManager: FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
        )
        await vm.loadGallery(projectId: "proj-1", dir: "")
        await vm.openFile(projectId: "proj-1", path: "img.png")
        XCTAssertEqual(vm.phase, .ready(.image(freshImageBytes)))

        let controller = MediaLightboxController(
            items: [
                MediaLightboxItem(id: "img.png", filename: "img.png", imageData: nil, mimeType: "image/png", etag: "\"v1\"")
            ],
            initialIndex: 0,
            loadResult: { item, forceReload in
                try await vm.fetchLightboxImage(item: item, forceReload: forceReload)
            },
            onForbidden: {
                vm.handleForbidden()
            }
        )

        lock.withLock {
            ifMatchHeaders.removeAll()
            metaFetchCount = 0
            rawFetchCount = 0
        }

        await controller.loadCurrentItemData()
        XCTAssertEqual(controller.loadErrorKind, .changed)
        XCTAssertEqual(lock.withLock { ifMatchHeaders }, ["\"v1\""])

        await controller.reloadCurrentItem()
        XCTAssertNil(controller.loadErrorKind)
        XCTAssertNil(controller.loadError)
        XCTAssertEqual(controller.resolvedData["img.png"], freshImageBytes)
        XCTAssertEqual(controller.currentItem?.etag, "\"v2\"")
        XCTAssertEqual(vm.gallery?.items.first?.etag, "\"v2\"")
        XCTAssertEqual(lock.withLock { metaFetchCount }, 1)
        XCTAssertEqual(lock.withLock { ifMatchHeaders }, ["\"v1\"", "\"v2\""])
        XCTAssertFalse(controller.isLoading)

        StubFileViewerURLProtocol.install { request in
            if (request.url?.path ?? "").hasSuffix("/meta") {
                return (403, ["Content-Type": "application/json"], Data("{\"error\":{\"code\":\"forbidden\",\"message\":\"denied\"}}".utf8))
            }
            return (200, ["Content-Type": "image/png", "ETag": "\"v3\""], freshImageBytes)
        }
        await controller.reloadCurrentItem()
        XCTAssertTrue(controller.isForbidden)
        XCTAssertEqual(vm.phase, .forbidden)
        XCTAssertTrue(controller.resolvedData.isEmpty)
    }

    @MainActor
    func testGalleryLightboxAndFetchEnforceExecutablePreviewableAndSizeGuards() async {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let box = ExecutableTestBox()
        let items = [
            GalleryItem(index: 0, path: "ok.png", name: "ok.png", sizeBytes: 128, etag: "\"ok\"", viewerKind: .image, mimeType: "image/png", isExecutable: false, previewable: true, maxPreviewBytes: 1024),
            GalleryItem(index: 1, path: "exec.png", name: "exec.png", sizeBytes: 128, etag: "\"ex\"", viewerKind: .image, mimeType: "image/png", isExecutable: true, previewable: true, maxPreviewBytes: 1024),
            GalleryItem(index: 2, path: "noprev.png", name: "noprev.png", sizeBytes: 128, etag: "\"np\"", viewerKind: .image, mimeType: "image/png", isExecutable: false, previewable: false, maxPreviewBytes: 1024),
            GalleryItem(index: 3, path: "big.png", name: "big.png", sizeBytes: 2048, etag: "\"bg\"", viewerKind: .image, mimeType: "image/png", isExecutable: false, previewable: true, maxPreviewBytes: 1024),
            GalleryItem(index: 4, path: "vec.svg", name: "vec.svg", sizeBytes: 64, etag: "\"sv\"", viewerKind: .svg, mimeType: "image/svg+xml", isExecutable: false, previewable: true, maxPreviewBytes: 1024),
            GalleryItem(index: 5, path: "ok2.jpg", name: "ok2.jpg", sizeBytes: 256, etag: "\"ok2\"", viewerKind: .image, mimeType: "image/jpeg", isExecutable: false, previewable: true, maxPreviewBytes: 1024)
        ]

        let source = StubFileViewerDataSource(
            metaHandler: { _, path in
                if path == "reload-exec.png" {
                    return FileMetaResponse(exists: true, path: path, name: path, sizeBytes: 10, etag: "\"r1\"", viewerKind: .image, mimeType: "image/png", isExecutable: true, previewable: true, maxPreviewBytes: 1024)
                }
                if path == "reload-noprev.png" {
                    return FileMetaResponse(exists: true, path: path, name: path, sizeBytes: 10, etag: "\"r2\"", viewerKind: .image, mimeType: "image/png", isExecutable: false, previewable: false, maxPreviewBytes: 1024)
                }
                if path == "reload-big.png" {
                    return FileMetaResponse(exists: true, path: path, name: path, sizeBytes: 2048, etag: "\"r3\"", viewerKind: .image, mimeType: "image/png", isExecutable: false, previewable: true, maxPreviewBytes: 1024)
                }
                if path == "reload-svg.png" {
                    return FileMetaResponse(exists: true, path: path, name: path, sizeBytes: 10, etag: "\"r4\"", viewerKind: .svg, mimeType: "image/svg+xml", isExecutable: false, previewable: true, maxPreviewBytes: 1024)
                }
                return FileMetaResponse(exists: true, path: path, name: path, sizeBytes: 128, etag: "\"ok\"", viewerKind: .image, mimeType: "image/png", isExecutable: false, previewable: true, maxPreviewBytes: 1024)
            },
            rawHandler: { _, _, _, _ in
                _ = box.recordRawFetch()
                return FileViewerRawPayload(data: Data([1, 2, 3]), etag: "\"ok\"", contentType: "image/png")
            },
            galleryHandler: { _, dir in
                GalleryResponse(dir: dir, items: items, truncated: false)
            }
        )

        let vm = FileViewerViewModel(
            dataSource: source,
            tempManager: FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
        )
        await vm.loadGallery(projectId: "p1", dir: "")
        await vm.openFile(projectId: "p1", path: "ok.png")
        let presentation = vm.lightboxItemsForCurrentImage(data: Data([1, 2, 3]))
        XCTAssertEqual(presentation.items.map(\.id), ["ok.png", "ok2.jpg"])
        XCTAssertEqual(presentation.initialIndex, 0)

        let countBefore = box.rawFetchCount()
        let blockedItems: [MediaLightboxItem] = [
            MediaLightboxItem(id: "exec.png", filename: "exec.png", mimeType: "image/png", etag: "\"ex\""),
            MediaLightboxItem(id: "noprev.png", filename: "noprev.png", mimeType: "image/png", etag: "\"np\""),
            MediaLightboxItem(id: "big.png", filename: "big.png", mimeType: "image/png", etag: "\"bg\""),
            MediaLightboxItem(id: "vec.svg", filename: "vec.svg", mimeType: "image/svg+xml", etag: "\"sv\"")
        ]
        for blocked in blockedItems {
            do {
                _ = try await vm.fetchLightboxImage(item: blocked, forceReload: false)
                XCTFail("Expected refusal for \(blocked.id)")
            } catch let error as FileViewerError {
                XCTAssertNotEqual(error.kind, .forbidden)
            } catch {
                XCTFail("Unexpected error for \(blocked.id): \(error)")
            }
        }
        let reloadBlocked: [MediaLightboxItem] = [
            MediaLightboxItem(id: "reload-exec.png", filename: "reload-exec.png", mimeType: "image/png", etag: nil),
            MediaLightboxItem(id: "reload-noprev.png", filename: "reload-noprev.png", mimeType: "image/png", etag: nil),
            MediaLightboxItem(id: "reload-big.png", filename: "reload-big.png", mimeType: "image/png", etag: nil),
            MediaLightboxItem(id: "reload-svg.png", filename: "reload-svg.png", mimeType: "image/png", etag: nil)
        ]
        for blocked in reloadBlocked {
            do {
                _ = try await vm.fetchLightboxImage(item: blocked, forceReload: true)
                XCTFail("Expected fresh meta refusal for \(blocked.id)")
            } catch is FileViewerError {
            } catch {
                XCTFail("Unexpected error for \(blocked.id): \(error)")
            }
        }
        XCTAssertEqual(box.rawFetchCount(), countBefore)
    }

    @MainActor
    func testHandleForbiddenDeletesBothPreviewAndExportTempFiles() async throws {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let tempManager = FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
        let pdfBytes = Data("%PDF-1.4 secret".utf8)
        let source = StubFileViewerDataSource(
            metaHandler: { _, path in
                FileMetaResponse(
                    exists: true,
                    path: path,
                    name: path,
                    sizeBytes: UInt64(pdfBytes.count),
                    etag: "\"pdf-v1\"",
                    viewerKind: .pdf,
                    mimeType: "application/pdf",
                    isExecutable: false,
                    previewable: true,
                    maxPreviewBytes: 1024
                )
            },
            rawHandler: { _, _, _, _ in
                FileViewerRawPayload(data: pdfBytes, etag: "\"pdf-v1\"", contentType: "application/pdf")
            }
        )

        let vm = FileViewerViewModel(dataSource: source, tempManager: tempManager)
        await vm.openFile(projectId: "p1", path: "report.pdf")
        guard case .ready(.pdf(let previewURL, _)) = vm.phase else {
            return XCTFail("Expected PDF preview")
        }
        let viewerExportURL = try XCTUnwrap(vm.createExportCopy(allowExport: true))
        let lightboxExportURL = try tempManager.createExportCopy(data: Data("lb-img".utf8), filename: "lb.png")

        XCTAssertTrue(FileManager.default.fileExists(atPath: previewURL.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: viewerExportURL.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: lightboxExportURL.path))

        vm.handleForbidden()
        XCTAssertEqual(vm.phase, .forbidden)
        XCTAssertFalse(FileManager.default.fileExists(atPath: previewURL.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: viewerExportURL.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: lightboxExportURL.path))

        let closeExportURL = try tempManager.createExportCopy(data: Data("close-copy".utf8), filename: "copy.txt")
        XCTAssertTrue(FileManager.default.fileExists(atPath: closeExportURL.path))
        vm.close()
        XCTAssertFalse(FileManager.default.fileExists(atPath: closeExportURL.path))
    }

    func testTempFileManagerSweepConcurrentRegistrationPreservesActiveDirs() async throws {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let staleDir = baseDir
            .appendingPathComponent("previews", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: staleDir, withIntermediateDirectories: true)
        try Data("stale".utf8).write(to: staleDir.appendingPathComponent("stale.pdf"))

        let sweeper = FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
        var createdManagers: [FileViewerTempFileManager] = []
        var liveURLs: [URL] = []

        await withTaskGroup(of: (FileViewerTempFileManager, URL)?.self) { group in
            for idx in 0..<24 {
                group.addTask {
                    let mgr = FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
                    guard let url = try? mgr.writePreviewFile(data: Data("live-\(idx)".utf8), filename: "f-\(idx).pdf") else {
                        return nil
                    }
                    return (mgr, url)
                }
                group.addTask {
                    sweeper.sweepStaleTempDirs()
                    return nil
                }
            }
            for await result in group {
                if let (mgr, url) = result {
                    createdManagers.append(mgr)
                    liveURLs.append(url)
                }
            }
        }

        XCTAssertEqual(liveURLs.count, 24)
        sweeper.sweepStaleTempDirs()
        XCTAssertFalse(FileManager.default.fileExists(atPath: staleDir.path))
        for url in liveURLs {
            XCTAssertTrue(FileManager.default.fileExists(atPath: url.path))
        }
        withExtendedLifetime(createdManagers) {}
    }

    @MainActor
    func testLightboxPrepareShareFailureDuringLoadDoesNotStickIsLoading() async throws {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let tempManager = FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
        var loadContinuation: CheckedContinuation<MediaLightboxLoadResult, Error>?
        var shareContinuation: CheckedContinuation<MediaLightboxLoadResult, Error>?
        var callCount = 0

        let controller = MediaLightboxController(
            items: [
                MediaLightboxItem(id: "slow.png", filename: "slow.png", imageData: nil, mimeType: "image/png", etag: "\"s1\"")
            ],
            initialIndex: 0,
            loadResult: { _, _ in
                callCount += 1
                if callCount == 1 {
                    return try await withCheckedThrowingContinuation { continuation in
                        loadContinuation = continuation
                    }
                }
                return try await withCheckedThrowingContinuation { continuation in
                    shareContinuation = continuation
                }
            },
            allowExport: true,
            tempManager: tempManager
        )

        let loadTask = Task { await controller.loadCurrentItemData() }
        try await Task.sleep(nanoseconds: 20_000_000)
        XCTAssertTrue(controller.isLoading)

        let shareTask = Task { await controller.prepareShare() }
        try await Task.sleep(nanoseconds: 20_000_000)

        shareContinuation?.resume(throwing: URLError(.timedOut))
        await shareTask.value
        XCTAssertEqual(controller.shareError, "공유할 파일을 준비하지 못했어요")
        XCTAssertTrue(controller.isLoading)

        loadContinuation?.resume(returning: MediaLightboxLoadResult(data: Data([0x01, 0x02]), etag: "\"s1\"", mimeType: "image/png", filename: "slow.png"))
        await loadTask.value

        XCTAssertFalse(controller.isLoading)
        XCTAssertEqual(controller.resolvedData["slow.png"], Data([0x01, 0x02]))
    }

    func testModalStateClearsLightboxShareAndQuickLookOnForbidden() throws {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let shareURL = baseDir.appendingPathComponent("share.pdf")
        let quickLookURL = baseDir.appendingPathComponent("preview.pdf")
        var cleanedURLs: [URL] = []

        var state = FileViewerModalState(
            lightbox: FileViewerLightboxPresentation(
                items: [
                    MediaLightboxItem(
                        id: "secret.png",
                        filename: "secret.png",
                        imageData: Data([0x89, 0x50, 0x4E, 0x47]),
                        mimeType: "image/png",
                        etag: "\"s1\""
                    )
                ],
                initialIndex: 0
            ),
            share: FileViewerSharePresentation(url: shareURL),
            quickLookURL: quickLookURL
        )

        state.handlePhaseChange(.ready(.text("ok"))) { cleanedURLs.append($0) }
        XCTAssertNotNil(state.lightbox)
        XCTAssertNotNil(state.share)
        XCTAssertNotNil(state.quickLookURL)
        XCTAssertTrue(cleanedURLs.isEmpty)

        state.handlePhaseChange(.forbidden) { cleanedURLs.append($0) }
        XCTAssertNil(state.lightbox)
        XCTAssertNil(state.share)
        XCTAssertNil(state.quickLookURL)
        XCTAssertEqual(cleanedURLs, [shareURL])
    }

    @MainActor
    func testLightboxItemsForCurrentImageEnforcesLatestMetaBeforeGalleryMatch() async {
        let staleGallery = GalleryResponse(
            dir: "images",
            items: [
                GalleryItem(
                    index: 0,
                    path: "images/shot.png",
                    name: "shot.png",
                    sizeBytes: 100,
                    etag: "\"g-v1\"",
                    viewerKind: .image,
                    mimeType: "image/png",
                    isExecutable: false,
                    previewable: true,
                    maxPreviewBytes: 1024
                ),
                GalleryItem(
                    index: 1,
                    path: "images/other.png",
                    name: "other.png",
                    sizeBytes: 100,
                    etag: "\"g-v2\"",
                    viewerKind: .image,
                    mimeType: "image/png",
                    isExecutable: false,
                    previewable: true,
                    maxPreviewBytes: 1024
                )
            ],
            truncated: false
        )

        let cases: [(isExecutable: Bool, previewable: Bool, sizeBytes: UInt64)] = [
            (true, true, 100),
            (false, false, 100),
            (false, true, 2048)
        ]

        for entry in cases {
            let baseDir = makeIsolatedBaseDir()
            defer { try? FileManager.default.removeItem(at: baseDir) }

            let source = StubFileViewerDataSource(
                metaHandler: { _, path in
                    FileMetaResponse(
                        exists: true,
                        path: path,
                        name: "shot.png",
                        sizeBytes: entry.sizeBytes,
                        etag: "\"m-v2\"",
                        viewerKind: .image,
                        mimeType: "image/png",
                        isExecutable: entry.isExecutable,
                        previewable: entry.previewable,
                        maxPreviewBytes: 1024
                    )
                },
                rawHandler: { _, _, _, _ in
                    FileViewerRawPayload(data: Data([1, 2, 3]), etag: "\"m-v2\"", contentType: "image/png")
                },
                galleryHandler: { _, _ in staleGallery }
            )
            let vm = FileViewerViewModel(
                dataSource: source,
                tempManager: FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
            )
            await vm.loadGallery(projectId: "p1", dir: "images")
            await vm.openFile(projectId: "p1", path: "images/shot.png")
            let result = vm.lightboxItemsForCurrentImage(data: Data([1, 2, 3]))
            XCTAssertTrue(result.items.isEmpty)
            XCTAssertEqual(result.initialIndex, 0)
        }

        let eligibleBaseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: eligibleBaseDir) }
        let eligibleSource = StubFileViewerDataSource(
            metaHandler: { _, path in
                FileMetaResponse(
                    exists: true,
                    path: path,
                    name: "shot.png",
                    sizeBytes: 100,
                    etag: "\"m-v2\"",
                    viewerKind: .image,
                    mimeType: "image/webp",
                    isExecutable: false,
                    previewable: true,
                    maxPreviewBytes: 1024
                )
            },
            rawHandler: { _, _, _, _ in
                FileViewerRawPayload(data: Data([1, 2, 3]), etag: "\"m-v2\"", contentType: "image/webp")
            },
            galleryHandler: { _, _ in staleGallery }
        )
        let eligibleVM = FileViewerViewModel(
            dataSource: eligibleSource,
            tempManager: FileViewerTempFileManager(baseDirectory: eligibleBaseDir, sweepStaleOnInit: false)
        )
        await eligibleVM.loadGallery(projectId: "p1", dir: "images")
        await eligibleVM.openFile(projectId: "p1", path: "images/shot.png")
        let eligibleResult = eligibleVM.lightboxItemsForCurrentImage(data: Data([1, 2, 3]))
        XCTAssertEqual(eligibleResult.items.count, 2)
        XCTAssertEqual(eligibleResult.initialIndex, 0)
        XCTAssertEqual(eligibleResult.items[0].etag, "\"m-v2\"")
        XCTAssertEqual(eligibleResult.items[0].mimeType, "image/webp")
    }

    @MainActor
    func testReloadCurrentItemInvalidatesInFlightPrepareShare() async throws {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let tempManager = FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
        let staleExport = try tempManager.createExportCopy(data: Data("stale-export".utf8), filename: "img.png")
        var shareContinuation: CheckedContinuation<MediaLightboxLoadResult, Error>?
        var callCount = 0

        let controller = MediaLightboxController(
            items: [
                MediaLightboxItem(id: "img.png", filename: "img.png", imageData: nil, mimeType: "image/png", etag: "\"v1\"")
            ],
            initialIndex: 0,
            loadResult: { _, forceReload in
                callCount += 1
                if !forceReload && callCount == 1 {
                    return try await withCheckedThrowingContinuation { continuation in
                        shareContinuation = continuation
                    }
                }
                return MediaLightboxLoadResult(data: Data("fresh-v2".utf8), etag: "\"v2\"", mimeType: "image/png", filename: "img.png")
            },
            allowExport: true,
            tempManager: tempManager
        )
        controller.shareRequest = MediaLightboxController.ExportShareItem(url: staleExport)

        let shareTask = Task { await controller.prepareShare() }
        try await Task.sleep(nanoseconds: 20_000_000)

        await controller.reloadCurrentItem()
        XCTAssertNil(controller.shareRequest)
        XCTAssertFalse(FileManager.default.fileExists(atPath: staleExport.path))
        XCTAssertEqual(controller.resolvedData["img.png"], Data("fresh-v2".utf8))
        XCTAssertEqual(controller.currentItem?.etag, "\"v2\"")

        shareContinuation?.resume(returning: MediaLightboxLoadResult(data: Data("stale-v1".utf8), etag: "\"v1\"", mimeType: "image/png", filename: "img.png"))
        await shareTask.value

        XCTAssertEqual(controller.resolvedData["img.png"], Data("fresh-v2".utf8))
        XCTAssertEqual(controller.currentItem?.etag, "\"v2\"")
        XCTAssertNil(controller.shareRequest)
    }

    func testCreateExportCopyDiscardsFileWhenCleanupAllRunsMidWrite() throws {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let manager = FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
        do {
            _ = try manager.createExportCopy(data: Data("secret-export".utf8), filename: "report.pdf") {
                manager.cleanupAll()
            }
            XCTFail("Expected CancellationError when cleanupAll ran during createExportCopy")
        } catch is CancellationError {
        }

        let exportsDir = baseDir.appendingPathComponent("exports", isDirectory: true)
        let remaining = (try? FileManager.default.contentsOfDirectory(atPath: exportsDir.path)) ?? []
        XCTAssertTrue(remaining.isEmpty)
    }

    @MainActor
    func testFetchLightboxImageThrowsCancellationOnProjectSwitchWithoutForbidden() async throws {
        for suspendStage in ["meta", "raw"] {
            let baseDir = makeIsolatedBaseDir()
            defer { try? FileManager.default.removeItem(at: baseDir) }

            let lock = NSLock()
            nonisolated(unsafe) var metaContinuation: CheckedContinuation<FileMetaResponse, Error>?
            nonisolated(unsafe) var rawContinuation: CheckedContinuation<FileViewerRawPayload, Error>?
            nonisolated(unsafe) var enteredContinuation: CheckedContinuation<Void, Never>?
            nonisolated(unsafe) var hasEntered = false
            let enteredSignal = Task {
                await withCheckedContinuation { continuation in
                    let shouldResume = lock.withLock { () -> Bool in
                        if hasEntered {
                            return true
                        }
                        enteredContinuation = continuation
                        return false
                    }
                    if shouldResume {
                        continuation.resume()
                    }
                }
            }

            let source = StubFileViewerDataSource(
                metaHandler: { projectId, path in
                    if projectId == "p1" && path == "shot.png" && suspendStage == "meta" {
                        return try await withCheckedThrowingContinuation { continuation in
                            let signal = lock.withLock { () -> CheckedContinuation<Void, Never>? in
                                metaContinuation = continuation
                                hasEntered = true
                                let s = enteredContinuation
                                enteredContinuation = nil
                                return s
                            }
                            signal?.resume()
                        }
                    }
                    if projectId == "p1" && path == "shot.png" {
                        return FileMetaResponse(
                            exists: true,
                            path: path,
                            name: path,
                            sizeBytes: 4,
                            etag: "\"p1-v1\"",
                            viewerKind: .image,
                            mimeType: "image/png",
                            isExecutable: false,
                            previewable: true,
                            maxPreviewBytes: 1024
                        )
                    }
                    return FileMetaResponse(
                        exists: true,
                        path: path,
                        name: path,
                        sizeBytes: 10,
                        etag: "\"p2-v1\"",
                        viewerKind: .code,
                        mimeType: "text/plain",
                        isExecutable: false,
                        previewable: true,
                        maxPreviewBytes: 1024
                    )
                },
                rawHandler: { projectId, path, _, _ in
                    if projectId == "p1" && path == "shot.png" && suspendStage == "raw" {
                        return try await withCheckedThrowingContinuation { continuation in
                            let signal = lock.withLock { () -> CheckedContinuation<Void, Never>? in
                                rawContinuation = continuation
                                hasEntered = true
                                let s = enteredContinuation
                                enteredContinuation = nil
                                return s
                            }
                            signal?.resume()
                        }
                    }
                    return FileViewerRawPayload(data: Data("p2-content".utf8), etag: "\"p2-v1\"", contentType: "text/plain")
                }
            )

            let vm = FileViewerViewModel(
                dataSource: source,
                tempManager: FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
            )
            await vm.openFile(projectId: "p1", path: "other.txt")

            let item = MediaLightboxItem(id: "shot.png", filename: "shot.png", mimeType: "image/png", etag: nil)
            let fetchTask = Task {
                try await vm.fetchLightboxImage(item: item, forceReload: true)
            }
            await enteredSignal.value

            await vm.openFile(projectId: "p2", path: "other.txt")
            XCTAssertEqual(vm.phase, .ready(.text("p2-content")))

            if suspendStage == "meta" {
                let continuation = lock.withLock { metaContinuation }
                continuation?.resume(returning: FileMetaResponse(
                    exists: true,
                    path: "shot.png",
                    name: "shot.png",
                    sizeBytes: 4,
                    etag: "\"p1-v1\"",
                    viewerKind: .image,
                    mimeType: "image/png",
                    isExecutable: false,
                    previewable: true,
                    maxPreviewBytes: 1024
                ))
            } else {
                let continuation = lock.withLock { rawContinuation }
                continuation?.resume(returning: FileViewerRawPayload(data: Data([1, 2, 3, 4]), etag: "\"p1-v1\"", contentType: "image/png"))
            }

            do {
                _ = try await fetchTask.value
                XCTFail("Expected CancellationError for project switch at \(suspendStage)")
            } catch is CancellationError {
            } catch {
                XCTFail("Unexpected error at \(suspendStage): \(error)")
            }
            XCTAssertEqual(vm.phase, .ready(.text("p2-content")))
        }
    }

    func testTextSearchCacheReusesSplitAndMatchesAcrossUnchangedUpdates() {
        var cache = FileViewerTextSearchCache()
        let firstDoc = "Alpha\nbeta\nALPHA two\ngamma\nalpha"

        cache.updateDocument(revision: 1, text: firstDoc)
        XCTAssertEqual(cache.lines, ["Alpha", "beta", "ALPHA two", "gamma", "alpha"])
        XCTAssertEqual(cache.matchedLines, [])
        XCTAssertEqual(cache.lineSplitCount, 1)
        XCTAssertEqual(cache.searchScanCount, 0)

        cache.updateDocument(revision: 1, text: firstDoc)
        XCTAssertEqual(cache.lineSplitCount, 1)
        XCTAssertEqual(cache.searchScanCount, 0)

        cache.updateQuery("  alpha ")
        XCTAssertEqual(cache.cachedQuery, "alpha")
        XCTAssertEqual(cache.matchedLines, [0, 2, 4])
        XCTAssertEqual(cache.lineSplitCount, 1)
        XCTAssertEqual(cache.searchScanCount, 1)

        cache.updateQuery("alpha")
        XCTAssertEqual(cache.lineSplitCount, 1)
        XCTAssertEqual(cache.searchScanCount, 1)

        let clampedLow = FileViewerTextSearchCache.activeMatch(in: cache.matchedLines, at: -3)
        XCTAssertEqual(clampedLow?.position, 0)
        XCTAssertEqual(clampedLow?.line, 0)
        let clampedHigh = FileViewerTextSearchCache.activeMatch(in: cache.matchedLines, at: 99)
        XCTAssertEqual(clampedHigh?.position, 2)
        XCTAssertEqual(clampedHigh?.line, 4)

        cache.updateQuery("beta")
        XCTAssertEqual(cache.matchedLines, [1])
        XCTAssertEqual(cache.lineSplitCount, 1)
        XCTAssertEqual(cache.searchScanCount, 2)

        cache.updateDocument(revision: 2, text: "one\nbeta\nBeta two")
        XCTAssertEqual(cache.lines, ["one", "beta", "Beta two"])
        XCTAssertEqual(cache.matchedLines, [1, 2])
        XCTAssertEqual(cache.lineSplitCount, 2)
        XCTAssertEqual(cache.searchScanCount, 3)

        cache.updateQuery("   ")
        XCTAssertEqual(cache.cachedQuery, "")
        XCTAssertEqual(cache.matchedLines, [])
        XCTAssertEqual(cache.lineSplitCount, 2)
        XCTAssertEqual(cache.searchScanCount, 3)

        cache.updateQuery("beta")
        XCTAssertEqual(cache.matchedLines, [1, 2])
        XCTAssertEqual(cache.lineSplitCount, 2)
        XCTAssertEqual(cache.searchScanCount, 4)

        cache.clear()
        XCTAssertNil(cache.documentRevision)
        XCTAssertNil(cache.cachedText)
        XCTAssertEqual(cache.cachedQuery, "")
        XCTAssertTrue(cache.lines.isEmpty)
        XCTAssertTrue(cache.matchedLines.isEmpty)
        XCTAssertEqual(cache.lineSplitCount, 2)
        XCTAssertEqual(cache.searchScanCount, 4)
        XCTAssertNil(FileViewerTextSearchCache.activeMatch(in: cache.matchedLines, at: 0))
    }

    @MainActor
    func testViewModelSearchCacheStepsReusesAndWipesOnSwitchCloseAndRevocation() async {
        let baseDir = makeIsolatedBaseDir()
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let docA = "first\nneedle one\nmiddle\nNEEDLE two\nlast\nneedle three"
        let docB = "header\nneedle replacement\nfooter"
        let source = StubFileViewerDataSource(
            metaHandler: { _, path in
                if path == "forbidden.txt" {
                    throw FileViewerError.fromHTTPStatus(403, code: "forbidden", message: "denied")
                }
                if path == "unauthorized.txt" {
                    throw DomainError.unauthorized
                }
                if path == "photo.png" {
                    return FileMetaResponse(
                        exists: true,
                        path: path,
                        name: path,
                        sizeBytes: 4,
                        etag: "\"img-1\"",
                        viewerKind: .image,
                        mimeType: "image/png",
                        isExecutable: false,
                        previewable: true,
                        maxPreviewBytes: 1024
                    )
                }
                return FileMetaResponse(
                    exists: true,
                    path: path,
                    name: path,
                    sizeBytes: UInt64((path == "a.txt" ? docA : docB).utf8.count),
                    etag: "\"\(path)-v1\"",
                    viewerKind: .code,
                    mimeType: "text/plain",
                    isExecutable: false,
                    previewable: true,
                    maxPreviewBytes: 4096
                )
            },
            rawHandler: { _, path, _, _ in
                if path == "photo.png" {
                    return FileViewerRawPayload(data: Data([1, 2, 3, 4]), etag: "\"img-1\"", contentType: "image/png")
                }
                let text = path == "a.txt" ? docA : docB
                return FileViewerRawPayload(data: Data(text.utf8), etag: "\"\(path)-v1\"", contentType: "text/plain")
            }
        )

        let vm = FileViewerViewModel(
            dataSource: source,
            tempManager: FileViewerTempFileManager(baseDirectory: baseDir, sweepStaleOnInit: false)
        )
        await vm.openFile(projectId: "p1", path: "a.txt")
        XCTAssertEqual(vm.textSearchCache.lineSplitCount, 1)
        XCTAssertEqual(vm.textSearchCache.searchScanCount, 0)

        vm.findQuery = "needle"
        let initialSnapshot = vm.textSearchSnapshot(for: docA)
        XCTAssertEqual(initialSnapshot.matchedLines, [1, 3, 5])
        XCTAssertEqual(initialSnapshot.activeMatchPosition, 0)
        XCTAssertEqual(initialSnapshot.activeMatchLine, 1)
        XCTAssertEqual(vm.textSearchCache.lineSplitCount, 1)
        XCTAssertEqual(vm.textSearchCache.searchScanCount, 1)

        vm.stepToNextMatch()
        let secondSnapshot = vm.textSearchSnapshot(for: docA)
        XCTAssertEqual(secondSnapshot.activeMatchPosition, 1)
        XCTAssertEqual(secondSnapshot.activeMatchLine, 3)

        vm.stepToNextMatch()
        vm.stepToNextMatch()
        let wrappedNextSnapshot = vm.textSearchSnapshot(for: docA)
        XCTAssertEqual(wrappedNextSnapshot.activeMatchPosition, 0)
        XCTAssertEqual(wrappedNextSnapshot.activeMatchLine, 1)

        vm.stepToPreviousMatch()
        let wrappedPrevSnapshot = vm.textSearchSnapshot(for: docA)
        XCTAssertEqual(wrappedPrevSnapshot.activeMatchPosition, 2)
        XCTAssertEqual(wrappedPrevSnapshot.activeMatchLine, 5)
        XCTAssertEqual(vm.textSearchCache.lineSplitCount, 1)
        XCTAssertEqual(vm.textSearchCache.searchScanCount, 1)

        vm.findQuery = " needle  "
        XCTAssertEqual(vm.currentMatchIndex, 2)
        XCTAssertEqual(vm.textSearchCache.searchScanCount, 1)

        vm.findQuery = "middle"
        XCTAssertEqual(vm.currentMatchIndex, 0)
        XCTAssertEqual(vm.textSearchSnapshot(for: docA).matchedLines, [2])
        XCTAssertEqual(vm.textSearchCache.lineSplitCount, 1)
        XCTAssertEqual(vm.textSearchCache.searchScanCount, 2)

        await vm.openFile(projectId: "p1", path: "b.txt")
        XCTAssertEqual(vm.findQuery, "")
        XCTAssertEqual(vm.currentMatchIndex, 0)
        XCTAssertEqual(vm.textSearchCache.lines, ["header", "needle replacement", "footer"])
        XCTAssertEqual(vm.textSearchCache.matchedLines, [])
        XCTAssertEqual(vm.textSearchCache.lineSplitCount, 2)
        XCTAssertEqual(vm.textSearchCache.searchScanCount, 2)

        vm.findQuery = "needle"
        XCTAssertEqual(vm.textSearchSnapshot(for: docB).matchedLines, [1])
        XCTAssertEqual(vm.textSearchCache.searchScanCount, 3)

        await vm.openFile(projectId: "p1", path: "unauthorized.txt")
        XCTAssertEqual(vm.phase, .forbidden)
        XCTAssertNil(vm.textSearchCache.cachedText)
        XCTAssertNil(vm.textSearchCache.documentRevision)
        XCTAssertTrue(vm.textSearchCache.lines.isEmpty)
        XCTAssertTrue(vm.textSearchCache.matchedLines.isEmpty)
        XCTAssertEqual(vm.findQuery, "")
        XCTAssertEqual(vm.currentMatchIndex, 0)
        XCTAssertEqual(vm.textSearchCache.lineSplitCount, 2)
        XCTAssertEqual(vm.textSearchCache.searchScanCount, 3)

        await vm.openFile(projectId: "p1", path: "a.txt")
        vm.findQuery = "needle"
        XCTAssertEqual(vm.textSearchCache.matchedLines, [1, 3, 5])
        await vm.openFile(projectId: "p1", path: "forbidden.txt")
        XCTAssertEqual(vm.phase, .forbidden)
        XCTAssertNil(vm.textSearchCache.cachedText)
        XCTAssertTrue(vm.textSearchCache.lines.isEmpty)
        XCTAssertTrue(vm.textSearchCache.matchedLines.isEmpty)

        vm.setStaticContent(
            title: "run.sh",
            path: "run.sh",
            content: "#!/bin/sh\necho needle",
            viewerKind: .executable,
            etag: "exec-1",
            isExecutable: true
        )
        XCTAssertNil(vm.textSearchCache.cachedText)
        XCTAssertTrue(vm.textSearchCache.lines.isEmpty)
        await vm.confirmExecutableContentView(projectId: nil)
        XCTAssertEqual(vm.textSearchCache.lines, ["#!/bin/sh", "echo needle"])
        vm.findQuery = "needle"
        XCTAssertEqual(vm.textSearchCache.matchedLines, [1])

        await vm.openFile(projectId: "p1", path: "photo.png")
        XCTAssertNil(vm.textSearchCache.cachedText)
        XCTAssertTrue(vm.textSearchCache.lines.isEmpty)
        XCTAssertTrue(vm.textSearchCache.matchedLines.isEmpty)

        vm.setStaticContent(title: "note.txt", path: "note.txt", content: "line1\nline2", viewerKind: .code)
        XCTAssertEqual(vm.textSearchCache.lines, ["line1", "line2"])
        vm.close()
        XCTAssertNil(vm.textSearchCache.cachedText)
        XCTAssertTrue(vm.textSearchCache.lines.isEmpty)
        XCTAssertTrue(vm.textSearchCache.matchedLines.isEmpty)
        XCTAssertEqual(vm.findQuery, "")
        XCTAssertEqual(vm.currentMatchIndex, 0)
    }
}
