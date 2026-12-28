import AgentFlowDomain
import Observation
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif
#if canImport(WebKit)
import WebKit
#endif
#if canImport(PDFKit)
import PDFKit
#endif
#if canImport(AVKit)
import AVKit
#endif
#if canImport(QuickLook) && os(iOS)
import QuickLook
#endif

public enum FileViewerLoadedContent: Sendable, Equatable {
    case html(sanitized: String, source: String)
    case markdown(String)
    case json(String)
    case csv(String)
    case text(String)
    case image(Data)
    case svg(sanitized: String, source: String)
    case pdf(fileURL: URL, data: Data)
    case audio(fileURL: URL, data: Data)
    case video(fileURL: URL, data: Data)
    case binary(data: Data?)
    case executableText(String)
}

private extension FileViewerLoadedContent {
    var searchableText: String? {
        switch self {
        case .html(_, let source), .svg(_, let source):
            return source
        case .markdown(let text),
             .json(let text),
             .csv(let text),
             .text(let text),
             .executableText(let text):
            return text
        case .image, .pdf, .audio, .video, .binary:
            return nil
        }
    }
}

public enum FileViewerPhase: Sendable, Equatable {
    case idle
    case loading
    case ready(FileViewerLoadedContent)
    case executableGate(FileMetaResponse)
    case forbidden
    case changed(String)
    case failed(FileViewerError)
}

private extension FileViewerPhase {
    var searchableText: String? {
        guard case .ready(let content) = self else {
            return nil
        }
        return content.searchableText
    }
}

struct FileViewerTextSearchSnapshot: Sendable, Equatable {
    let lines: [String]
    let matchedLines: [Int]
    let activeMatchPosition: Int?
    let activeMatchLine: Int?
}

struct FileViewerTextSearchCache: Sendable, Equatable {
    private(set) var documentRevision: UInt64?
    private(set) var cachedText: String?
    private(set) var cachedQuery: String = ""
    private(set) var lines: [String] = []
    private(set) var matchedLines: [Int] = []
    private(set) var lineSplitCount: Int = 0
    private(set) var searchScanCount: Int = 0

    static func normalizeQuery(_ query: String) -> String {
        query.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    static func activeMatch(in matchedLines: [Int], at index: Int) -> (position: Int, line: Int)? {
        guard !matchedLines.isEmpty else {
            return nil
        }
        let position = min(max(0, index), matchedLines.count - 1)
        return (position: position, line: matchedLines[position])
    }

    mutating func updateDocument(revision: UInt64, text: String) {
        if documentRevision == revision && cachedText == text {
            return
        }
        documentRevision = revision
        cachedText = text
        lines = text.components(separatedBy: "\n")
        lineSplitCount &+= 1
        if cachedQuery.isEmpty {
            matchedLines = []
        } else {
            matchedLines = Self.computeMatches(in: lines, normalizedQuery: cachedQuery)
            searchScanCount &+= 1
        }
    }

    mutating func updateQuery(_ query: String) {
        let normalized = Self.normalizeQuery(query)
        guard normalized != cachedQuery else {
            return
        }
        cachedQuery = normalized
        guard cachedText != nil, !normalized.isEmpty else {
            matchedLines = []
            return
        }
        matchedLines = Self.computeMatches(in: lines, normalizedQuery: normalized)
        searchScanCount &+= 1
    }

    mutating func clear() {
        documentRevision = nil
        cachedText = nil
        cachedQuery = ""
        lines = []
        matchedLines = []
    }

    private static func computeMatches(in lines: [String], normalizedQuery: String) -> [Int] {
        var indices: [Int] = []
        for index in lines.indices where lines[index].localizedCaseInsensitiveContains(normalizedQuery) {
            indices.append(index)
        }
        return indices
    }
}

@MainActor
@Observable
public final class FileViewerViewModel {
    public nonisolated static let maxExecutablePreviewBytes: Int = 1_048_576

    public let viewerId: UUID
    public let tempManager: FileViewerTempFileManager
    private let dataSource: (any FileViewerDataSource)?

    public private(set) var generation: UInt64 = 0
    public private(set) var galleryGeneration: UInt64 = 0
    public private(set) var selectedProjectId: String?
    public private(set) var selectedPath: String?
    public private(set) var selectedEtag: String?
    public private(set) var meta: FileMetaResponse?
    public private(set) var phase: FileViewerPhase = .idle {
        didSet {
            syncTextSearchCache()
        }
    }
    public private(set) var gallery: GalleryResponse?
    public private(set) var galleryError: FileViewerError?
    public private(set) var isGalleryLoading = false
    public private(set) var isTruncated = false
    public private(set) var confirmedExecutableKeys: Set<String> = []
    public private(set) var lastObservedToken: FileViewerRequestToken?
    private var pendingStaticExecutable: (path: String, etag: String, content: String)?

    public var layoutMode: FileViewerLayoutMode = .list
    public var contentMode: FileViewerContentMode = .preview
    public var findQuery: String = "" {
        didSet {
            let normalized = FileViewerTextSearchCache.normalizeQuery(findQuery)
            if normalized != textSearchCache.cachedQuery {
                currentMatchIndex = 0
                textSearchCache.updateQuery(findQuery)
            }
        }
    }
    public var currentMatchIndex: Int = 0
    private(set) var textSearchCache = FileViewerTextSearchCache()

    private final class TaskBag: @unchecked Sendable {
        private let lock = NSLock()
        private var activeTask: Task<Void, Never>?
        private var galleryTask: Task<Void, Never>?

        func replaceActive(_ task: Task<Void, Never>) {
            let old = lock.withLock { () -> Task<Void, Never>? in
                let prev = activeTask
                activeTask = task
                return prev
            }
            old?.cancel()
        }

        func replaceGallery(_ task: Task<Void, Never>) {
            let old = lock.withLock { () -> Task<Void, Never>? in
                let prev = galleryTask
                galleryTask = task
                return prev
            }
            old?.cancel()
        }

        func cancelActive() {
            let task = lock.withLock { () -> Task<Void, Never>? in
                let current = activeTask
                activeTask = nil
                return current
            }
            task?.cancel()
        }

        func cancelAll() {
            let (active, gallery) = lock.withLock { () -> (Task<Void, Never>?, Task<Void, Never>?) in
                let a = activeTask
                let g = galleryTask
                activeTask = nil
                galleryTask = nil
                return (a, g)
            }
            active?.cancel()
            gallery?.cancel()
        }
    }

    private let taskBag = TaskBag()

    public init(
        viewerId: UUID = UUID(),
        dataSource: (any FileViewerDataSource)? = nil,
        tempManager: FileViewerTempFileManager? = nil
    ) {
        self.viewerId = viewerId
        self.dataSource = dataSource
        self.tempManager = tempManager ?? FileViewerTempFileManager(viewerId: viewerId)
    }

    deinit {
        taskBag.cancelAll()
        tempManager.cleanupAll()
    }

    public static func executableConfirmationKey(path: String, etag: String) -> String {
        "\(path)\u{0}\(etag)"
    }

    public func isExecutableConfirmed(path: String, etag: String) -> Bool {
        confirmedExecutableKeys.contains(Self.executableConfirmationKey(path: path, etag: etag))
    }

    private static func validateExecutableData(_ data: Data) -> Result<String, FileViewerError> {
        if data.count > maxExecutablePreviewBytes {
            return .failure(FileViewerError(
                kind: .tooLarge,
                code: "executable_too_large",
                message: "1 MiB를 넘는 실행 파일은 메타데이터만 표시해요"
            ))
        }
        if data.contains(0x00) {
            return .failure(FileViewerError(
                kind: .unsupported,
                code: "executable_binary",
                message: "바이너리 실행 파일은 메타데이터만 표시해요"
            ))
        }
        guard let text = String(data: data, encoding: .utf8) else {
            return .failure(FileViewerError(
                kind: .unsupported,
                code: "executable_encoding",
                message: "평문으로 열 수 없는 실행 파일이에요"
            ))
        }
        return .success(text)
    }

    public func setStaticContent(
        title: String,
        path: String,
        content: String,
        viewerKind: ViewerKind,
        etag: String = "static",
        isExecutable: Bool = false,
        isTruncated: Bool = false
    ) {
        taskBag.cancelActive()
        generation &+= 1
        tempManager.cleanupPreview()
        pendingStaticExecutable = nil
        let effectiveExecutable = isExecutable || viewerKind == .executable
        let syntheticMeta = FileMetaResponse(
            exists: true,
            path: path,
            name: title,
            sizeBytes: UInt64(content.utf8.count),
            etag: etag,
            viewerKind: viewerKind,
            mimeType: "text/plain",
            isExecutable: effectiveExecutable,
            previewable: !effectiveExecutable && viewerKind != .binary,
            maxPreviewBytes: UInt64(Self.maxExecutablePreviewBytes)
        )
        selectedPath = path
        selectedEtag = etag
        meta = syntheticMeta
        self.isTruncated = isTruncated
        findQuery = ""
        currentMatchIndex = 0
        lastObservedToken = FileViewerRequestToken(
            viewerId: viewerId,
            generation: generation,
            path: path,
            etag: etag
        )
        if effectiveExecutable && !isExecutableConfirmed(path: path, etag: etag) {
            pendingStaticExecutable = (path: path, etag: etag, content: content)
            phase = .executableGate(syntheticMeta)
            return
        }
        if effectiveExecutable {
            switch Self.validateExecutableData(Data(content.utf8)) {
            case .success(let text):
                contentMode = .source
                phase = .ready(.executableText(text))
            case .failure(let error):
                contentMode = .source
                phase = .failed(error)
            }
            return
        }
        switch viewerKind {
        case .html, .svg:
            contentMode = .source
            phase = .ready(.text(content))
        case .markdown:
            contentMode = .preview
            phase = .ready(.markdown(content))
        case .json:
            contentMode = .preview
            phase = .ready(.json(content))
        case .csv:
            contentMode = .preview
            phase = .ready(.csv(content))
        default:
            contentMode = .source
            phase = .ready(.text(content))
        }
    }

    public func loadGallery(projectId: String, dir: String = "") async {
        guard let dataSource else { return }
        galleryGeneration &+= 1
        let expectedGen = galleryGeneration
        isGalleryLoading = true
        galleryError = nil

        let task = Task { [weak self] in
            do {
                let response = try await dataSource.fetchGallery(projectId: projectId, dir: dir)
                guard let self, !Task.isCancelled, self.galleryGeneration == expectedGen else { return }
                self.gallery = response
                self.isGalleryLoading = false
            } catch is CancellationError {
                return
            } catch DomainError.unauthorized {
                guard let self, !Task.isCancelled, self.galleryGeneration == expectedGen else { return }
                self.handleForbidden()
            } catch let viewerError as FileViewerError {
                guard let self, !Task.isCancelled, self.galleryGeneration == expectedGen else { return }
                if viewerError.kind == .forbidden {
                    self.handleForbidden()
                } else {
                    self.galleryError = viewerError
                    self.isGalleryLoading = false
                }
            } catch {
                guard let self, !Task.isCancelled, self.galleryGeneration == expectedGen else { return }
                self.galleryError = FileViewerError(kind: .network(error.localizedDescription), message: error.localizedDescription)
                self.isGalleryLoading = false
            }
        }
        taskBag.replaceGallery(task)
        await task.value
    }

    public func openFile(projectId: String, path: String, expectedEtag: String? = nil) async {
        guard let dataSource else { return }
        taskBag.cancelActive()
        generation &+= 1
        let expectedGen = generation
        let token = FileViewerRequestToken(
            viewerId: viewerId,
            generation: expectedGen,
            path: path,
            etag: expectedEtag
        )
        tempManager.cleanupPreview()
        pendingStaticExecutable = nil
        isTruncated = false
        selectedProjectId = projectId
        selectedPath = path
        selectedEtag = expectedEtag
        meta = nil
        findQuery = ""
        currentMatchIndex = 0
        phase = .loading
        lastObservedToken = token

        let task = Task { [weak self] in
            do {
                let fetchedMeta = try await dataSource.fetchMeta(projectId: projectId, path: path)
                guard let self, !Task.isCancelled, self.isCurrent(token) else { return }

                if let expectedEtag, !FileViewerTextPolicy.etagsMatch(expectedEtag, fetchedMeta.etag) {
                    self.tempManager.cleanupPreview()
                    self.meta = nil
                    self.selectedEtag = fetchedMeta.etag
                    self.phase = .changed("파일이 바뀌었어요. 다시 열어 주세요")
                    return
                }

                self.meta = fetchedMeta
                self.selectedEtag = fetchedMeta.etag
                self.lastObservedToken = FileViewerRequestToken(
                    viewerId: self.viewerId,
                    generation: expectedGen,
                    path: path,
                    etag: fetchedMeta.etag
                )

                if fetchedMeta.isExecutable && !self.isExecutableConfirmed(path: fetchedMeta.path, etag: fetchedMeta.etag) {
                    self.phase = .executableGate(fetchedMeta)
                    return
                }

                self.contentMode = fetchedMeta.viewerKind.supportsSourceToggle ? .preview : .source
                let content = try await self.loadContent(
                    dataSource: dataSource,
                    projectId: projectId,
                    meta: fetchedMeta,
                    token: token
                )
                guard !Task.isCancelled, self.isCurrent(token, expectedEtag: fetchedMeta.etag) else {
                    return
                }
                self.phase = .ready(content)
            } catch is CancellationError {
                return
            } catch DomainError.unauthorized {
                guard let self, !Task.isCancelled, self.isCurrent(token) else { return }
                self.handleForbidden()
            } catch let viewerError as FileViewerError {
                guard let self, !Task.isCancelled, self.isCurrent(token) else { return }
                self.handleError(viewerError)
            } catch {
                guard let self, !Task.isCancelled, self.isCurrent(token) else { return }
                self.handleError(FileViewerError(kind: .network(error.localizedDescription), message: error.localizedDescription))
            }
        }
        taskBag.replaceActive(task)
        await task.value
    }

    public func confirmExecutableContentView(projectId: String? = nil) async {
        guard case .executableGate(let gatedMeta) = phase else { return }
        let key = Self.executableConfirmationKey(path: gatedMeta.path, etag: gatedMeta.etag)
        confirmedExecutableKeys.insert(key)

        if let pending = pendingStaticExecutable,
           pending.path == gatedMeta.path,
           pending.etag == gatedMeta.etag {
            pendingStaticExecutable = nil
            if gatedMeta.sizeBytes > UInt64(Self.maxExecutablePreviewBytes) {
                contentMode = .source
                phase = .failed(FileViewerError(
                    kind: .tooLarge,
                    code: "executable_too_large",
                    message: "1 MiB를 넘는 실행 파일은 메타데이터만 표시해요"
                ))
                return
            }
            switch Self.validateExecutableData(Data(pending.content.utf8)) {
            case .success(let text):
                contentMode = .source
                phase = .ready(.executableText(text))
            case .failure(let error):
                contentMode = .source
                phase = .failed(error)
            }
            return
        }

        if gatedMeta.sizeBytes > UInt64(Self.maxExecutablePreviewBytes) {
            contentMode = .source
            phase = .failed(FileViewerError(
                kind: .tooLarge,
                code: "executable_too_large",
                message: "1 MiB를 넘는 실행 파일은 메타데이터만 표시해요"
            ))
            return
        }

        guard let dataSource, let targetProject = projectId ?? selectedProjectId else { return }

        taskBag.cancelActive()
        generation &+= 1
        let expectedGen = generation
        let token = FileViewerRequestToken(
            viewerId: viewerId,
            generation: expectedGen,
            path: gatedMeta.path,
            etag: gatedMeta.etag
        )
        phase = .loading
        lastObservedToken = token

        let task = Task { [weak self] in
            do {
                let raw = try await dataSource.fetchRaw(
                    projectId: targetProject,
                    path: gatedMeta.path,
                    expectedEtag: gatedMeta.etag,
                    byteRange: nil
                )
                guard let self, !Task.isCancelled, self.isCurrent(token) else { return }
                if let actualEtag = raw.etag, !FileViewerTextPolicy.etagsMatch(gatedMeta.etag, actualEtag) {
                    self.tempManager.cleanupPreview()
                    self.phase = .changed("파일이 바뀌었어요. 다시 열어 주세요")
                    return
                }
                switch Self.validateExecutableData(raw.data) {
                case .success(let text):
                    self.contentMode = .source
                    self.phase = .ready(.executableText(text))
                case .failure(let error):
                    self.contentMode = .source
                    self.phase = .failed(error)
                }
            } catch is CancellationError {
                return
            } catch DomainError.unauthorized {
                guard let self, !Task.isCancelled, self.isCurrent(token) else { return }
                self.handleForbidden()
            } catch let viewerError as FileViewerError {
                guard let self, !Task.isCancelled, self.isCurrent(token) else { return }
                self.handleError(viewerError)
            } catch {
                guard let self, !Task.isCancelled, self.isCurrent(token) else { return }
                self.handleError(FileViewerError(kind: .network(error.localizedDescription), message: error.localizedDescription))
            }
        }
        taskBag.replaceActive(task)
        await task.value
    }

    public func lightboxItemsForCurrentImage(data: Data) -> (items: [MediaLightboxItem], initialIndex: Int) {
        let currentPath = selectedPath ?? ""
        let currentMeta = (meta?.path == currentPath) ? meta : nil
        guard let currentMeta, currentMeta.isLightboxEligible else {
            return ([], 0)
        }
        if let gallery {
            let mediaItems = gallery.items.filter(\.isLightboxEligible)
            if let matchedIndex = mediaItems.firstIndex(where: { $0.path == currentPath }) {
                let items = mediaItems.map { item in
                    if item.path == currentPath {
                        return MediaLightboxItem(
                            id: currentMeta.path,
                            filename: currentMeta.name,
                            imageData: data,
                            mimeType: currentMeta.mimeType,
                            etag: currentMeta.etag
                        )
                    }
                    return MediaLightboxItem(
                        id: item.path,
                        filename: item.name,
                        imageData: nil,
                        mimeType: item.mimeType,
                        etag: item.etag
                    )
                }
                return (items, matchedIndex)
            }
        }
        return (
            [MediaLightboxItem(id: currentMeta.path, filename: currentMeta.name, imageData: data, mimeType: currentMeta.mimeType, etag: currentMeta.etag)],
            0
        )
    }

    private func updateGalleryItem(with freshMeta: FileMetaResponse) {
        guard let existingGallery = gallery,
              let index = existingGallery.items.firstIndex(where: { $0.path == freshMeta.path }) else {
            return
        }
        var updatedItems = existingGallery.items
        let previous = updatedItems[index]
        updatedItems[index] = GalleryItem(
            index: previous.index,
            path: freshMeta.path,
            name: freshMeta.name,
            sizeBytes: freshMeta.sizeBytes,
            etag: freshMeta.etag,
            viewerKind: freshMeta.viewerKind,
            mimeType: freshMeta.mimeType,
            isExecutable: freshMeta.isExecutable,
            previewable: freshMeta.previewable,
            maxPreviewBytes: freshMeta.maxPreviewBytes
        )
        gallery = GalleryResponse(
            dir: existingGallery.dir,
            items: updatedItems,
            truncated: existingGallery.truncated
        )
    }

    public func fetchLightboxImage(
        item: MediaLightboxItem,
        forceReload: Bool = false
    ) async throws -> MediaLightboxLoadResult {
        guard phase != .forbidden else {
            throw FileViewerError.fromHTTPStatus(403, code: "forbidden", message: nil)
        }
        guard let dataSource, let projectId = selectedProjectId else {
            throw FileViewerError(kind: .unsupported, message: "이미지를 불러올 수 없어요")
        }
        if let mimeType = item.mimeType?.lowercased(), mimeType.contains("svg") {
            throw FileViewerError(
                kind: .unsupported,
                code: "svg_blocked",
                message: "SVG 파일은 라이트박스에서 열 수 없어요"
            )
        }
        do {
            let matchingGalleryItem = gallery?.items.first(where: { $0.path == item.id })
            let matchingMeta = (meta?.path == item.id) ? meta : nil
            let providedEtag = FileViewerTextPolicy.normalizedEtag(item.etag)
            let needsFreshMeta = forceReload
                || providedEtag == nil
                || (matchingGalleryItem == nil && matchingMeta == nil)

            let expectedEtag: String?
            let resolvedMimeType: String?
            let resolvedFilename: String?
            let maxBytes: UInt64

            if needsFreshMeta {
                let freshMeta = try await dataSource.fetchMeta(projectId: projectId, path: item.id)
                guard selectedProjectId == projectId else {
                    throw CancellationError()
                }
                guard phase != .forbidden else {
                    throw FileViewerError.fromHTTPStatus(403, code: "forbidden", message: nil)
                }
                if selectedPath == freshMeta.path {
                    meta = freshMeta
                    selectedEtag = freshMeta.etag
                }
                updateGalleryItem(with: freshMeta)
                if let refusal = FileViewerEligibility.isLightboxImageAllowed(
                    viewerKind: freshMeta.viewerKind,
                    mimeType: freshMeta.mimeType,
                    isExecutable: freshMeta.isExecutable,
                    previewable: freshMeta.previewable,
                    sizeBytes: freshMeta.sizeBytes,
                    maxPreviewBytes: freshMeta.maxPreviewBytes
                ) {
                    throw refusal
                }
                expectedEtag = FileViewerTextPolicy.normalizedEtag(freshMeta.etag)
                resolvedMimeType = freshMeta.mimeType
                resolvedFilename = freshMeta.name
                maxBytes = freshMeta.maxPreviewBytes
            } else {
                if let matchingGalleryItem,
                   let refusal = FileViewerEligibility.isLightboxImageAllowed(
                       viewerKind: matchingGalleryItem.viewerKind,
                       mimeType: matchingGalleryItem.mimeType,
                       isExecutable: matchingGalleryItem.isExecutable,
                       previewable: matchingGalleryItem.previewable,
                       sizeBytes: matchingGalleryItem.sizeBytes,
                       maxPreviewBytes: matchingGalleryItem.maxPreviewBytes
                   ) {
                    throw refusal
                }
                if let matchingMeta,
                   let refusal = FileViewerEligibility.isLightboxImageAllowed(
                       viewerKind: matchingMeta.viewerKind,
                       mimeType: matchingMeta.mimeType,
                       isExecutable: matchingMeta.isExecutable,
                       previewable: matchingMeta.previewable,
                       sizeBytes: matchingMeta.sizeBytes,
                       maxPreviewBytes: matchingMeta.maxPreviewBytes
                   ) {
                    throw refusal
                }
                expectedEtag = providedEtag
                resolvedMimeType = matchingGalleryItem?.mimeType ?? matchingMeta?.mimeType ?? item.mimeType
                resolvedFilename = matchingGalleryItem?.name ?? matchingMeta?.name ?? item.filename
                maxBytes = matchingGalleryItem?.maxPreviewBytes ?? matchingMeta?.maxPreviewBytes ?? 0
            }

            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: item.id,
                expectedEtag: expectedEtag,
                byteRange: nil
            )
            guard selectedProjectId == projectId else {
                throw CancellationError()
            }
            guard phase != .forbidden else {
                throw FileViewerError.fromHTTPStatus(403, code: "forbidden", message: nil)
            }
            if let expectedEtag,
               let actualEtag = raw.etag,
               !FileViewerTextPolicy.etagsMatch(expectedEtag, actualEtag) {
                throw FileViewerError(
                    kind: .changed,
                    code: "preview_changed",
                    message: "파일이 바뀌었어요. 다시 열어 주세요"
                )
            }
            if let contentType = raw.contentType?.lowercased(), contentType.contains("svg") {
                throw FileViewerError(
                    kind: .unsupported,
                    code: "svg_blocked",
                    message: "SVG 파일은 라이트박스에서 열 수 없어요"
                )
            }
            if maxBytes > 0 && UInt64(raw.data.count) > maxBytes {
                throw FileViewerError(
                    kind: .tooLarge,
                    code: "too_large",
                    message: "미리보기 크기를 넘었어요"
                )
            }
            return MediaLightboxLoadResult(
                data: raw.data,
                etag: expectedEtag ?? raw.etag,
                mimeType: resolvedMimeType ?? raw.contentType,
                filename: resolvedFilename
            )
        } catch DomainError.unauthorized {
            handleForbidden()
            throw FileViewerError.fromHTTPStatus(401, code: "unauthorized", message: nil)
        } catch let viewerError as FileViewerError {
            if viewerError.kind == .forbidden {
                handleForbidden()
            }
            throw viewerError
        }
    }

    public func fetchLightboxImageData(item: MediaLightboxItem) async throws -> Data {
        try await fetchLightboxImage(item: item, forceReload: item.etag == nil).data
    }

    public func exportBinaryCopy(allowExport: Bool) async -> URL? {
        guard allowExport, !isTruncated, let meta, meta.viewerKind == .binary, !meta.isExecutable else {
            return nil
        }
        if case .ready(.binary(let cached?)) = phase {
            return try? tempManager.createExportCopy(data: cached, filename: meta.name)
        }
        guard let dataSource, let projectId = selectedProjectId else {
            return nil
        }
        let expectedGen = generation
        let token = FileViewerRequestToken(
            viewerId: viewerId,
            generation: expectedGen,
            path: meta.path,
            etag: meta.etag
        )
        do {
            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: meta.path,
                expectedEtag: meta.etag,
                byteRange: nil
            )
            guard !Task.isCancelled, isCurrent(token, expectedEtag: meta.etag) else {
                return nil
            }
            if let actualEtag = raw.etag, !FileViewerTextPolicy.etagsMatch(meta.etag, actualEtag) {
                tempManager.cleanupPreview()
                phase = .changed("파일이 바뀌었어요. 다시 열어 주세요")
                return nil
            }
            phase = .ready(.binary(data: raw.data))
            return try? tempManager.createExportCopy(data: raw.data, filename: meta.name)
        } catch is CancellationError {
            return nil
        } catch DomainError.unauthorized {
            if !Task.isCancelled, isCurrent(token) {
                handleForbidden()
            }
            return nil
        } catch let viewerError as FileViewerError {
            if !Task.isCancelled, isCurrent(token) {
                handleError(viewerError)
            }
            return nil
        } catch {
            if !Task.isCancelled, isCurrent(token) {
                handleError(FileViewerError(kind: .network(error.localizedDescription), message: error.localizedDescription))
            }
            return nil
        }
    }

    public func reloadCurrent(projectId: String? = nil) async {
        guard let targetProject = projectId ?? selectedProjectId,
              let targetPath = selectedPath else {
            return
        }
        await openFile(projectId: targetProject, path: targetPath, expectedEtag: nil)
    }

    public func handleForbidden() {
        taskBag.cancelAll()
        generation &+= 1
        galleryGeneration &+= 1
        tempManager.cleanupAll()
        pendingStaticExecutable = nil
        isTruncated = false
        meta = nil
        gallery = nil
        galleryError = nil
        selectedEtag = nil
        findQuery = ""
        currentMatchIndex = 0
        isGalleryLoading = false
        phase = .forbidden
    }

    public func close() {
        taskBag.cancelAll()
        generation &+= 1
        galleryGeneration &+= 1
        tempManager.cleanupAll()
        pendingStaticExecutable = nil
        isTruncated = false
        meta = nil
        selectedPath = nil
        selectedEtag = nil
        findQuery = ""
        currentMatchIndex = 0
        phase = .idle
    }

    public func createExportCopy(allowExport: Bool) -> URL? {
        guard allowExport, !isTruncated, let meta, !meta.isExecutable else {
            return nil
        }
        let payloadData: Data?
        switch phase {
        case .ready(.image(let data)),
             .ready(.pdf(_, let data)),
             .ready(.audio(_, let data)),
             .ready(.video(_, let data)):
            payloadData = data
        case .ready(.binary(let data)):
            payloadData = data
        case .ready(.html(_, let source)),
             .ready(.svg(_, let source)):
            payloadData = Data(source.utf8)
        case .ready(.markdown(let text)),
             .ready(.json(let text)),
             .ready(.csv(let text)),
             .ready(.text(let text)):
            payloadData = Data(text.utf8)
        case .ready(.executableText), .executableGate, .idle, .loading, .forbidden, .changed, .failed:
            payloadData = nil
        }
        guard let payloadData else { return nil }
        return try? tempManager.createExportCopy(data: payloadData, filename: meta.name)
    }

    public func cleanupExportCopy(_ url: URL) {
        tempManager.cleanupExportCopy(url)
    }

    public func stepToNextMatch() {
        let count = textSearchCache.matchedLines.count
        guard count > 0 else {
            currentMatchIndex = 0
            return
        }
        let current = min(max(0, currentMatchIndex), count - 1)
        currentMatchIndex = (current + 1) % count
    }

    public func stepToPreviousMatch() {
        let count = textSearchCache.matchedLines.count
        guard count > 0 else {
            currentMatchIndex = 0
            return
        }
        let current = min(max(0, currentMatchIndex), count - 1)
        currentMatchIndex = (current - 1 + count) % count
    }

    func textSearchSnapshot(for text: String) -> FileViewerTextSearchSnapshot {
        let matchesCache = textSearchCache.cachedText == text && textSearchCache.documentRevision == generation
        let lines = matchesCache ? textSearchCache.lines : text.components(separatedBy: "\n")
        let matchedLines: [Int]
        if matchesCache {
            matchedLines = textSearchCache.matchedLines
        } else {
            let normalized = FileViewerTextSearchCache.normalizeQuery(findQuery)
            matchedLines = normalized.isEmpty
                ? []
                : lines.indices.filter { lines[$0].localizedCaseInsensitiveContains(normalized) }
        }
        let active = FileViewerTextSearchCache.activeMatch(in: matchedLines, at: currentMatchIndex)
        return FileViewerTextSearchSnapshot(
            lines: lines,
            matchedLines: matchedLines,
            activeMatchPosition: active?.position,
            activeMatchLine: active?.line
        )
    }

    private func syncTextSearchCache() {
        guard let text = phase.searchableText else {
            textSearchCache.clear()
            return
        }
        textSearchCache.updateDocument(revision: generation, text: text)
    }

    private func isCurrent(_ token: FileViewerRequestToken, expectedEtag: String? = nil) -> Bool {
        token.matches(
            viewerId: viewerId,
            generation: generation,
            path: selectedPath ?? "",
            expectedEtag: expectedEtag
        )
    }

    private func handleError(_ error: FileViewerError) {
        switch error.kind {
        case .forbidden:
            handleForbidden()
        case .changed:
            tempManager.cleanupPreview()
            phase = .changed(error.message)
        default:
            tempManager.cleanupPreview()
            phase = .failed(error)
        }
    }

    private func loadContent(
        dataSource: any FileViewerDataSource,
        projectId: String,
        meta: FileMetaResponse,
        token: FileViewerRequestToken
    ) async throws -> FileViewerLoadedContent {
        if meta.isExecutable {
            if meta.sizeBytes > UInt64(Self.maxExecutablePreviewBytes) {
                throw FileViewerError(
                    kind: .tooLarge,
                    code: "executable_too_large",
                    message: "1 MiB를 넘는 실행 파일은 메타데이터만 표시해요"
                )
            }
            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: meta.path,
                expectedEtag: meta.etag,
                byteRange: nil
            )
            if let actualEtag = raw.etag, !FileViewerTextPolicy.etagsMatch(meta.etag, actualEtag) {
                throw FileViewerError(
                    kind: .changed,
                    code: "preview_changed",
                    message: "파일이 바뀌었어요. 다시 열어 주세요"
                )
            }
            switch Self.validateExecutableData(raw.data) {
            case .success(let text):
                return .executableText(text)
            case .failure(let error):
                throw error
            }
        }
        if meta.viewerKind == .binary {
            return .binary(data: nil)
        }
        if meta.sizeBytes > meta.maxPreviewBytes && meta.maxPreviewBytes > 0 {
            throw FileViewerError(kind: .tooLarge, message: "미리보기 크기를 넘었어요")
        }

        switch meta.viewerKind {
        case .html:
            let preview = try await dataSource.fetchPreview(projectId: projectId, path: meta.path)
            if !FileViewerTextPolicy.etagsMatch(meta.etag, preview.etag) {
                throw FileViewerError(
                    kind: .changed,
                    code: "preview_changed",
                    message: "파일이 바뀌었어요. 다시 열어 주세요"
                )
            }
            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: meta.path,
                expectedEtag: meta.etag,
                byteRange: nil
            )
            if let actualEtag = raw.etag, !FileViewerTextPolicy.etagsMatch(meta.etag, actualEtag) {
                throw FileViewerError(
                    kind: .changed,
                    code: "preview_changed",
                    message: "파일이 바뀌었어요. 다시 열어 주세요"
                )
            }
            let source = String(data: raw.data, encoding: .utf8) ?? preview.body
            return .html(sanitized: preview.body, source: source)

        case .svg:
            let preview = try await dataSource.fetchPreview(projectId: projectId, path: meta.path)
            if !FileViewerTextPolicy.etagsMatch(meta.etag, preview.etag) {
                throw FileViewerError(
                    kind: .changed,
                    code: "preview_changed",
                    message: "파일이 바뀌었어요. 다시 열어 주세요"
                )
            }
            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: meta.path,
                expectedEtag: meta.etag,
                byteRange: nil
            )
            if let actualEtag = raw.etag, !FileViewerTextPolicy.etagsMatch(meta.etag, actualEtag) {
                throw FileViewerError(
                    kind: .changed,
                    code: "preview_changed",
                    message: "파일이 바뀌었어요. 다시 열어 주세요"
                )
            }
            let source = String(data: raw.data, encoding: .utf8) ?? preview.body
            return .svg(sanitized: preview.body, source: source)

        case .markdown:
            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: meta.path,
                expectedEtag: meta.etag,
                byteRange: nil
            )
            guard let text = String(data: raw.data, encoding: .utf8) else {
                throw FileViewerError(kind: .unsupported, message: "UTF-8 텍스트로 읽지 못했어요")
            }
            return .markdown(text)

        case .json:
            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: meta.path,
                expectedEtag: meta.etag,
                byteRange: nil
            )
            guard let text = String(data: raw.data, encoding: .utf8) else {
                throw FileViewerError(kind: .unsupported, message: "UTF-8 JSON으로 읽지 못했어요")
            }
            return .json(text)

        case .csv:
            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: meta.path,
                expectedEtag: meta.etag,
                byteRange: nil
            )
            guard let text = String(data: raw.data, encoding: .utf8) else {
                throw FileViewerError(kind: .unsupported, message: "UTF-8 CSV로 읽지 못했어요")
            }
            return .csv(text)

        case .code:
            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: meta.path,
                expectedEtag: meta.etag,
                byteRange: nil
            )
            guard let text = String(data: raw.data, encoding: .utf8) else {
                throw FileViewerError(kind: .unsupported, message: "UTF-8 텍스트로 읽지 못했어요")
            }
            return .text(text)

        case .image:
            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: meta.path,
                expectedEtag: meta.etag,
                byteRange: nil
            )
            return .image(raw.data)

        case .pdf:
            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: meta.path,
                expectedEtag: meta.etag,
                byteRange: nil
            )
            if let actualEtag = raw.etag, !FileViewerTextPolicy.etagsMatch(meta.etag, actualEtag) {
                throw FileViewerError(
                    kind: .changed,
                    code: "preview_changed",
                    message: "파일이 바뀌었어요. 다시 열어 주세요"
                )
            }
            guard !Task.isCancelled, isCurrent(token, expectedEtag: meta.etag) else {
                throw CancellationError()
            }
            let url = try tempManager.writePreviewFile(data: raw.data, filename: meta.name)
            return .pdf(fileURL: url, data: raw.data)

        case .audio:
            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: meta.path,
                expectedEtag: meta.etag,
                byteRange: nil
            )
            if let actualEtag = raw.etag, !FileViewerTextPolicy.etagsMatch(meta.etag, actualEtag) {
                throw FileViewerError(
                    kind: .changed,
                    code: "preview_changed",
                    message: "파일이 바뀌었어요. 다시 열어 주세요"
                )
            }
            guard !Task.isCancelled, isCurrent(token, expectedEtag: meta.etag) else {
                throw CancellationError()
            }
            let url = try tempManager.writePreviewFile(data: raw.data, filename: meta.name)
            return .audio(fileURL: url, data: raw.data)

        case .video:
            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: meta.path,
                expectedEtag: meta.etag,
                byteRange: nil
            )
            if let actualEtag = raw.etag, !FileViewerTextPolicy.etagsMatch(meta.etag, actualEtag) {
                throw FileViewerError(
                    kind: .changed,
                    code: "preview_changed",
                    message: "파일이 바뀌었어요. 다시 열어 주세요"
                )
            }
            guard !Task.isCancelled, isCurrent(token, expectedEtag: meta.etag) else {
                throw CancellationError()
            }
            let url = try tempManager.writePreviewFile(data: raw.data, filename: meta.name)
            return .video(fileURL: url, data: raw.data)

        case .binary:
            return .binary(data: nil)

        case .executable:
            if meta.sizeBytes > UInt64(Self.maxExecutablePreviewBytes) {
                throw FileViewerError(
                    kind: .tooLarge,
                    code: "executable_too_large",
                    message: "1 MiB를 넘는 실행 파일은 메타데이터만 표시해요"
                )
            }
            let raw = try await dataSource.fetchRaw(
                projectId: projectId,
                path: meta.path,
                expectedEtag: meta.etag,
                byteRange: nil
            )
            switch Self.validateExecutableData(raw.data) {
            case .success(let text):
                return .executableText(text)
            case .failure(let error):
                throw error
            }
        }
    }
}

struct FileViewerLightboxPresentation: Identifiable {
    let id = UUID()
    let items: [MediaLightboxItem]
    let initialIndex: Int
}

struct FileViewerSharePresentation: Identifiable {
    let id = UUID()
    let url: URL
}

struct FileViewerModalState {
    var lightbox: FileViewerLightboxPresentation?
    var share: FileViewerSharePresentation?
    var quickLookURL: URL?

    mutating func handlePhaseChange(_ phase: FileViewerPhase, cleanupExport: (URL) -> Void) {
        if phase == .forbidden {
            lightbox = nil
            clearShareAndQuickLook(cleanupExport: cleanupExport)
        }
    }

    mutating func clearShareAndQuickLook(cleanupExport: (URL) -> Void) {
        if let url = share?.url {
            cleanupExport(url)
            share = nil
        }
        quickLookURL = nil
    }
}

public struct FileViewer: View {
    @Environment(\.colorScheme) private var colorScheme
    @Bindable private var viewModel: FileViewerViewModel
    private let projectId: String?
    private let initialPath: String?
    private let galleryDir: String?
    private let allowExport: Bool
    private let onDismiss: (() -> Void)?

    @State private var modalState = FileViewerModalState()
    @State private var jsonShowTable = false

    public init(
        viewModel: FileViewerViewModel,
        projectId: String? = nil,
        initialPath: String? = nil,
        galleryDir: String? = nil,
        allowExport: Bool = false,
        onDismiss: (() -> Void)? = nil
    ) {
        self.viewModel = viewModel
        self.projectId = projectId
        self.initialPath = initialPath
        self.galleryDir = galleryDir
        self.allowExport = allowExport
        self.onDismiss = onDismiss
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(spacing: 0) {
            headerBar(palette: palette)
            Rectangle()
                .fill(palette.line)
                .frame(height: AgentFlowBorder.hairline)

            contentBody(palette: palette)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(palette.bg.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-file-viewer")
        .task {
            if let projectId {
                if let galleryDir {
                    await viewModel.loadGallery(projectId: projectId, dir: galleryDir)
                }
                if let initialPath {
                    await viewModel.openFile(projectId: projectId, path: initialPath)
                }
            }
        }
        .onChange(of: viewModel.phase) { _, newPhase in
            modalState.handlePhaseChange(newPhase) { url in
                viewModel.cleanupExportCopy(url)
            }
        }
        .onDisappear {
            modalState.clearShareAndQuickLook { url in
                viewModel.cleanupExportCopy(url)
            }
            viewModel.tempManager.cleanupPreview()
        }
        #if os(iOS)
        .fullScreenCover(item: $modalState.lightbox) { presentation in
            MediaLightbox(
                items: presentation.items,
                initialIndex: presentation.initialIndex,
                loadResult: { item, forceReload in
                    try await viewModel.fetchLightboxImage(item: item, forceReload: forceReload)
                },
                allowExport: allowExport && !viewModel.isTruncated,
                tempManager: viewModel.tempManager,
                onForbidden: {
                    viewModel.handleForbidden()
                },
                onDismiss: { modalState.lightbox = nil }
            )
        }
        .sheet(item: $modalState.share) { item in
            FileViewerActivityShareSheet(url: item.url) {
                viewModel.cleanupExportCopy(item.url)
                if modalState.share?.id == item.id {
                    modalState.share = nil
                }
            }
        }
        .sheet(isPresented: Binding(
            get: { modalState.quickLookURL != nil },
            set: { if !$0 { modalState.quickLookURL = nil } }
        )) {
            if let quickLookURL = modalState.quickLookURL {
                FileViewerQuickLookSheet(url: quickLookURL) {
                    modalState.quickLookURL = nil
                }
            }
        }
        #else
        .sheet(item: $modalState.lightbox) { presentation in
            MediaLightbox(
                items: presentation.items,
                initialIndex: presentation.initialIndex,
                loadResult: { item, forceReload in
                    try await viewModel.fetchLightboxImage(item: item, forceReload: forceReload)
                },
                allowExport: allowExport && !viewModel.isTruncated,
                tempManager: viewModel.tempManager,
                onForbidden: {
                    viewModel.handleForbidden()
                },
                onDismiss: { modalState.lightbox = nil }
            )
            .frame(minWidth: 520, minHeight: 420)
        }
        #endif
    }

    private var canToggleSourceMode: Bool {
        guard let meta = viewModel.meta, meta.viewerKind.supportsSourceToggle, !meta.isExecutable else {
            return false
        }
        switch viewModel.phase {
        case .ready(.html), .ready(.svg), .ready(.markdown), .ready(.json), .ready(.csv):
            return true
        default:
            return false
        }
    }

    private func triggerShareExport() {
        guard allowExport, !viewModel.isTruncated else { return }
        if case .ready(.binary(nil)) = viewModel.phase {
            Task {
                if let url = await viewModel.exportBinaryCopy(allowExport: allowExport) {
                    #if os(iOS)
                    modalState.share = FileViewerSharePresentation(url: url)
                    #else
                    viewModel.cleanupExportCopy(url)
                    #endif
                }
            }
            return
        }
        if let url = viewModel.createExportCopy(allowExport: allowExport) {
            #if os(iOS)
            modalState.share = FileViewerSharePresentation(url: url)
            #else
            viewModel.cleanupExportCopy(url)
            #endif
        }
    }

    private func headerBar(palette: AgentFlowPalette) -> some View {
        let title = viewModel.meta?.name
            ?? viewModel.selectedPath?.split(separator: "/").last.map(String.init)
            ?? "파일"
        return HStack(spacing: AgentFlowSpace.u2) {
            if let onDismiss {
                Button {
                    viewModel.close()
                    onDismiss()
                } label: {
                    Image(systemName: "chevron.backward")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                        .foregroundStyle(palette.fg)
                        .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .keyboardShortcut(.cancelAction)
                .accessibilityLabel("뒤로")
                .accessibilityIdentifier("file-viewer-close")
            }

            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(verbatim: FileViewerTextPolicy.middleTruncateFilename(title, maxCharacters: 30))
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .truncationMode(.middle)
                if let meta = viewModel.meta {
                    Text("\(meta.viewerKind.labelKo) · \(FileViewerTextPolicy.formatByteSize(meta.sizeBytes))")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            if viewModel.selectedPath == nil && viewModel.gallery != nil {
                layoutToggle(palette: palette)
            } else if canToggleSourceMode {
                sourceToggle(palette: palette)
            }

            if allowExport,
               !viewModel.isTruncated,
               let meta = viewModel.meta,
               !meta.isExecutable,
               case .ready = viewModel.phase {
                Button {
                    triggerShareExport()
                } label: {
                    Image(systemName: "square.and.arrow.up")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                        .foregroundStyle(palette.fg)
                        .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("공유")
                .accessibilityIdentifier("file-viewer-share")
            }
        }
        .padding(.horizontal, AgentFlowSpace.u2)
        .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)
        .background(palette.bg)
    }

    private func layoutToggle(palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u1) {
            ForEach(FileViewerLayoutMode.allCases, id: \.self) { mode in
                let isSelected = viewModel.layoutMode == mode
                Button {
                    viewModel.layoutMode = mode
                } label: {
                    Image(systemName: mode == .list ? "list.bullet" : "square.grid.2x2")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                        .foregroundStyle(isSelected ? palette.actionInk : palette.fg2)
                        .frame(width: AgentFlowComponentSize.controlSm, height: AgentFlowComponentSize.controlSm)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                .fill(isSelected ? palette.action : palette.s2)
                        )
                }
                .buttonStyle(.plain)
                .accessibilityLabel(mode == .list ? "목록 보기" : "격자 보기")
                .accessibilityIdentifier("file-viewer-layout-\(mode.rawValue)")
            }
        }
    }

    private func sourceToggle(palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u1) {
            Button {
                viewModel.contentMode = .preview
            } label: {
                Text("미리보기")
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(viewModel.contentMode == .preview ? palette.actionInk : palette.fg2)
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .padding(.vertical, AgentFlowSpace.u1_5)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                            .fill(viewModel.contentMode == .preview ? palette.action : palette.s2)
                    )
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("file-viewer-mode-preview")

            Button {
                viewModel.contentMode = .source
            } label: {
                Text("소스")
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(viewModel.contentMode == .source ? palette.actionInk : palette.fg2)
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .padding(.vertical, AgentFlowSpace.u1_5)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                            .fill(viewModel.contentMode == .source ? palette.action : palette.s2)
                    )
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("file-viewer-mode-source")
        }
    }

    @ViewBuilder
    private func contentBody(palette: AgentFlowPalette) -> some View {
        switch viewModel.phase {
        case .idle:
            if let gallery = viewModel.gallery {
                galleryView(gallery, palette: palette)
            } else if viewModel.isGalleryLoading {
                ProgressView("목록 불러오는 중")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let error = viewModel.galleryError {
                stateNotice(
                    icon: "exclamationmark.triangle",
                    title: "목록을 불러오지 못했어요",
                    detail: error.message,
                    tint: palette.failed,
                    palette: palette
                )
            } else {
                stateNotice(
                    icon: "folder",
                    title: "이 폴더에 파일이 없어요",
                    detail: "파일을 고르면 여기에서 바로 읽을 수 있어요.",
                    tint: palette.fg3,
                    palette: palette
                )
            }

        case .loading:
            ProgressView("파일 불러오는 중")
                .frame(maxWidth: .infinity, maxHeight: .infinity)

        case .forbidden:
            stateNotice(
                icon: "lock.slash",
                title: "이 파일을 볼 권한이 없어요",
                detail: "미리보기와 임시 사본을 모두 지웠어요.",
                tint: palette.failed,
                palette: palette
            )
            .accessibilityIdentifier("file-viewer-forbidden")

        case .changed(let message):
            VStack(spacing: AgentFlowSpace.u3) {
                stateNotice(
                    icon: "arrow.clockwise.circle",
                    title: message,
                    detail: "최신 버전을 다시 불러와 확인해 주세요.",
                    tint: palette.needs,
                    palette: palette
                )
                Button("다시 열기") {
                    Task { await viewModel.reloadCurrent(projectId: projectId) }
                }
                .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
                .accessibilityIdentifier("file-viewer-reload")
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

        case .failed(let error):
            VStack(spacing: AgentFlowSpace.u3) {
                stateNotice(
                    icon: "exclamationmark.triangle",
                    title: error.message,
                    detail: error.code ?? "",
                    tint: palette.failed,
                    palette: palette
                )
                Button("다시 시도") {
                    Task { await viewModel.reloadCurrent(projectId: projectId) }
                }
                .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

        case .executableGate(let meta):
            executableWarningGate(meta: meta, palette: palette)

        case .ready(let content):
            loadedContentView(content, palette: palette)
        }
    }

    private func galleryView(_ gallery: GalleryResponse, palette: AgentFlowPalette) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if gallery.items.isEmpty {
                    stateNotice(
                        icon: "folder",
                        title: "이 폴더에 파일이 없어요",
                        detail: "표시할 파일이 없습니다.",
                        tint: palette.fg3,
                        palette: palette
                    )
                } else if viewModel.layoutMode == .grid {
                    let columns = [
                        GridItem(.flexible(), spacing: AgentFlowSpace.u2),
                        GridItem(.flexible(), spacing: AgentFlowSpace.u2)
                    ]
                    LazyVGrid(columns: columns, spacing: AgentFlowSpace.u3) {
                        ForEach(gallery.items) { item in
                            Button {
                                if let projectId {
                                    Task { await viewModel.openFile(projectId: projectId, path: item.path, expectedEtag: item.etag) }
                                }
                            } label: {
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                                    ZStack {
                                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                            .fill(palette.s2)
                                        Image(systemName: symbolName(for: item.viewerKind))
                                            .font(.system(size: AgentFlowComponentSize.iconLg))
                                            .foregroundStyle(palette.fg2)
                                    }
                                    .aspectRatio(1, contentMode: .fit)
                                    .overlay(
                                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                            .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                                    )

                                    Text(verbatim: item.name)
                                        .font(AgentFlowFont.xxs.weight(.medium))
                                        .foregroundStyle(palette.fg)
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                }
                            }
                            .buttonStyle(TactileCardButtonStyle())
                            .accessibilityIdentifier("file-viewer-grid-item-\(item.index)")
                        }
                    }
                } else {
                    VStack(spacing: AgentFlowSpace.u2) {
                        ForEach(gallery.items) { item in
                            Button {
                                if let projectId {
                                    Task { await viewModel.openFile(projectId: projectId, path: item.path, expectedEtag: item.etag) }
                                }
                            } label: {
                                HStack(spacing: AgentFlowSpace.u3) {
                                    Image(systemName: symbolName(for: item.viewerKind))
                                        .font(.system(size: AgentFlowComponentSize.iconLg))
                                        .foregroundStyle(palette.fg2)
                                        .frame(width: AgentFlowComponentSize.controlSm, height: AgentFlowComponentSize.controlSm)
                                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                        Text(verbatim: item.name)
                                            .font(AgentFlowFont.ui.weight(.medium))
                                            .foregroundStyle(palette.fg)
                                            .lineLimit(1)
                                            .truncationMode(.middle)
                                        Text("\(item.viewerKind.labelKo) · \(FileViewerTextPolicy.formatByteSize(item.sizeBytes))")
                                            .font(AgentFlowFont.xxxs)
                                            .foregroundStyle(palette.fg3)
                                    }
                                    Spacer(minLength: 0)
                                }
                                .padding(AgentFlowSpace.u3)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .fill(palette.lift)
                                )
                                .overlay(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                                )
                            }
                            .buttonStyle(TactileCardButtonStyle())
                            .accessibilityIdentifier("file-viewer-list-item-\(item.index)")
                        }
                    }
                }

                if gallery.truncated {
                    Text("불러온 항목만 표시하고 있어요.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                }
            }
            .padding(AgentFlowSpace.u4)
        }
    }

    private func executableWarningGate(meta: FileMetaResponse, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
            HStack(alignment: .top, spacing: AgentFlowSpace.u3) {
                Image(systemName: "exclamationmark.triangle.fill")
                    .font(.system(size: AgentFlowComponentSize.iconLg))
                    .foregroundStyle(palette.failed)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text("실행하면 이 기기의 파일이 바뀔 수 있어요")
                        .font(AgentFlowFont.title)
                        .foregroundStyle(palette.fg)
                    Text("실행 파일(\(meta.name))은 자동으로 열거나 실행하지 않아요. 필요하면 읽기 전용 텍스트로만 내용을 확인할 수 있어요.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(AgentFlowSpace.u4)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                    .fill(palette.s1)
            )
            .overlay(
                RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                    .strokeBorder(palette.failed.opacity(0.45), lineWidth: AgentFlowBorder.hairline)
            )

            VStack(spacing: AgentFlowSpace.u2) {
                if let onDismiss {
                    Button("취소") {
                        viewModel.close()
                        onDismiss()
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .accessibilityIdentifier("file-viewer-exec-cancel")
                }

                Button("내용 보기") {
                    Task { await viewModel.confirmExecutableContentView(projectId: projectId) }
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .accessibilityIdentifier("file-viewer-exec-confirm")
            }

            Spacer(minLength: 0)
        }
        .padding(AgentFlowSpace.u4)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("file-viewer-executable-gate")
    }

    @ViewBuilder
    private func loadedContentView(_ content: FileViewerLoadedContent, palette: AgentFlowPalette) -> some View {
        switch content {
        case .html(let sanitized, let source):
            VStack(spacing: 0) {
                noticeStrip(text: "스크립트와 외부 자료는 불러오지 않았어요", palette: palette)
                if viewModel.contentMode == .preview {
                    SandboxedStaticHtmlView(
                        html: FileViewerHtmlDocument.wrapStaticDocument(sanitized),
                        fallbackSource: source
                    )
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    selectableTextViewer(source, showLineNumbers: true, palette: palette)
                }
            }

        case .svg(let sanitized, let source):
            VStack(spacing: 0) {
                noticeStrip(text: "스크립트와 외부 자료는 불러오지 않았어요", palette: palette)
                if viewModel.contentMode == .preview {
                    SandboxedStaticHtmlView(
                        html: FileViewerHtmlDocument.wrapStaticDocument(sanitized),
                        fallbackSource: source
                    )
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    selectableTextViewer(source, showLineNumbers: true, palette: palette)
                }
            }

        case .markdown(let text):
            if viewModel.contentMode == .preview {
                ScrollView {
                    MarkdownText(text)
                        .textSelection(.enabled)
                        .padding(AgentFlowSpace.u4)
                }
            } else {
                selectableTextViewer(text, showLineNumbers: true, palette: palette)
            }

        case .json(let text):
            if viewModel.contentMode == .preview {
                jsonPreviewView(text, palette: palette)
            } else {
                selectableTextViewer(text, showLineNumbers: true, palette: palette)
            }

        case .csv(let text):
            if viewModel.contentMode == .preview {
                csvPreviewView(text, palette: palette)
            } else {
                selectableTextViewer(text, showLineNumbers: true, palette: palette)
            }

        case .text(let text):
            selectableTextViewer(text, showLineNumbers: true, palette: palette)

        case .executableText(let text):
            VStack(spacing: 0) {
                noticeStrip(text: "실행 파일의 읽기 전용 평문 내용이에요", palette: palette)
                selectableTextViewer(text, showLineNumbers: true, palette: palette)
            }

        case .image(let data):
            imagePreviewView(data: data, palette: palette)

        case .pdf(let fileURL, _):
            VStack(spacing: 0) {
                #if canImport(PDFKit)
                FileViewerPDFView(url: fileURL)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                #else
                stateNotice(
                    icon: "doc.richtext",
                    title: "이 기기에서는 PDF 미리보기를 지원하지 않아요",
                    detail: viewModel.meta?.name ?? "",
                    tint: palette.fg3,
                    palette: palette
                )
                #endif
                #if canImport(QuickLook) && os(iOS)
                if allowExport && QLPreviewController.canPreview(fileURL as NSURL) {
                    quickLookBar(url: fileURL, palette: palette)
                }
                #endif
            }

        case .audio(let fileURL, _), .video(let fileURL, _):
            VStack(spacing: 0) {
                #if canImport(AVKit)
                FileViewerMediaPlayerView(url: fileURL)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                #else
                stateNotice(
                    icon: "play.rectangle",
                    title: "이 기기에서는 미디어 재생을 지원하지 않아요",
                    detail: viewModel.meta?.name ?? "",
                    tint: palette.fg3,
                    palette: palette
                )
                #endif
                #if canImport(QuickLook) && os(iOS)
                if allowExport && QLPreviewController.canPreview(fileURL as NSURL) {
                    quickLookBar(url: fileURL, palette: palette)
                }
                #endif
            }

        case .binary(let data):
            let byteCount = data.map { UInt64($0.count) } ?? viewModel.meta?.sizeBytes ?? 0
            VStack(spacing: AgentFlowSpace.u3) {
                stateNotice(
                    icon: "doc",
                    title: "이 형식은 미리 볼 수 없어요",
                    detail: "\(viewModel.meta?.mimeType ?? "application/octet-stream") · \(FileViewerTextPolicy.formatByteSize(byteCount))",
                    tint: palette.fg3,
                    palette: palette
                )
                if allowExport && !viewModel.isTruncated {
                    Button("공유하기") {
                        triggerShareExport()
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func noticeStrip(text: String, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            Image(systemName: "shield.lefthalf.filled")
                .font(.system(size: AgentFlowComponentSize.iconSm))
                .foregroundStyle(palette.fg3)
            Text(verbatim: text)
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg2)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.vertical, AgentFlowSpace.u2)
        .background(palette.s1)
    }

    private func quickLookBar(url: URL, palette: AgentFlowPalette) -> some View {
        HStack {
            Spacer()
            Button("시스템 미리보기로 열기") {
                modalState.quickLookURL = url
            }
            .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
        }
        .padding(AgentFlowSpace.u3)
        .background(palette.s1)
    }

    private func imagePreviewView(data: Data, palette: AgentFlowPalette) -> some View {
        let img = decodedImage(from: data)
        return VStack(spacing: AgentFlowSpace.u3) {
            if let img {
                Button {
                    openLightboxForCurrentImage(data: data)
                } label: {
                    img
                        .resizable()
                        .scaledToFit()
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .padding(AgentFlowSpace.u3)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("크게 보기")
                .accessibilityIdentifier("file-viewer-open-lightbox")
            } else {
                stateNotice(
                    icon: "photo",
                    title: "이미지를 해석하지 못했어요",
                    detail: viewModel.meta?.name ?? "",
                    tint: palette.failed,
                    palette: palette
                )
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(palette.sunk)
    }

    private func openLightboxForCurrentImage(data: Data) {
        let presentation = viewModel.lightboxItemsForCurrentImage(data: data)
        guard !presentation.items.isEmpty else { return }
        modalState.lightbox = FileViewerLightboxPresentation(
            items: presentation.items,
            initialIndex: presentation.initialIndex
        )
    }

    private func csvPreviewView(_ text: String, palette: AgentFlowPalette) -> some View {
        switch FileViewerCsvParser.parse(text) {
        case .exceededLimit(let reason):
            return AnyView(
                VStack(spacing: 0) {
                    noticeStrip(text: reason, palette: palette)
                    selectableTextViewer(text, showLineNumbers: true, palette: palette)
                }
            )
        case .table(let headers, let rows):
            return AnyView(
                ScrollView([.horizontal, .vertical]) {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        HStack(spacing: 0) {
                            ForEach(Array(headers.enumerated()), id: \.offset) { _, header in
                                Text(verbatim: header)
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                    .padding(.horizontal, AgentFlowSpace.u3)
                                    .padding(.vertical, AgentFlowSpace.u2)
                                    .frame(minWidth: AgentFlowComponentSize.avatarMd * 3, alignment: .leading)
                                    .background(palette.s2)
                                    .border(palette.line, width: AgentFlowBorder.hairline)
                            }
                        }
                        ForEach(Array(rows.enumerated()), id: \.offset) { rowIndex, row in
                            HStack(spacing: 0) {
                                ForEach(0..<max(headers.count, row.count), id: \.self) { colIndex in
                                    let cell = colIndex < row.count ? row[colIndex] : ""
                                    Text(verbatim: cell)
                                        .font(AgentFlowFont.monoSmall)
                                        .foregroundStyle(palette.fg2)
                                        .textSelection(.enabled)
                                        .padding(.horizontal, AgentFlowSpace.u3)
                                        .padding(.vertical, AgentFlowSpace.u1_5)
                                        .frame(minWidth: AgentFlowComponentSize.avatarMd * 3, alignment: .leading)
                                        .background(rowIndex.isMultiple(of: 2) ? palette.bg : palette.s1)
                                        .border(palette.line, width: AgentFlowBorder.hairline)
                                }
                            }
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                }
            )
        }
    }

    private func jsonPreviewView(_ text: String, palette: AgentFlowPalette) -> some View {
        switch FileViewerJsonParser.parse(text) {
        case .exceededLimit(let reason), .invalid(let reason):
            return AnyView(
                VStack(spacing: 0) {
                    noticeStrip(text: reason, palette: palette)
                    selectableTextViewer(text, showLineNumbers: true, palette: palette)
                }
            )
        case .parsed(let root, let table):
            return AnyView(
                VStack(spacing: 0) {
                    if table != nil {
                        HStack(spacing: AgentFlowSpace.u2) {
                            Spacer()
                            Button(jsonShowTable ? "트리 보기" : "표 보기") {
                                jsonShowTable.toggle()
                            }
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.fg)
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .padding(.vertical, AgentFlowSpace.u1_5)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                    .fill(palette.s2)
                            )
                            .buttonStyle(.plain)
                        }
                        .padding(.horizontal, AgentFlowSpace.u3)
                        .padding(.vertical, AgentFlowSpace.u2)
                        .background(palette.s1)
                    }
                    if jsonShowTable, let table {
                        ScrollView([.horizontal, .vertical]) {
                            LazyVStack(alignment: .leading, spacing: 0) {
                                HStack(spacing: 0) {
                                    ForEach(Array(table.columns.enumerated()), id: \.offset) { _, col in
                                        Text(verbatim: col)
                                            .font(AgentFlowFont.xxs.weight(.semibold))
                                            .foregroundStyle(palette.fg)
                                            .padding(.horizontal, AgentFlowSpace.u3)
                                            .padding(.vertical, AgentFlowSpace.u2)
                                            .frame(minWidth: AgentFlowComponentSize.avatarMd * 3, alignment: .leading)
                                            .background(palette.s2)
                                            .border(palette.line, width: AgentFlowBorder.hairline)
                                    }
                                }
                                ForEach(Array(table.rows.enumerated()), id: \.offset) { rowIndex, row in
                                    HStack(spacing: 0) {
                                        ForEach(Array(row.enumerated()), id: \.offset) { _, cell in
                                            Text(verbatim: cell)
                                                .font(AgentFlowFont.monoSmall)
                                                .foregroundStyle(palette.fg2)
                                                .textSelection(.enabled)
                                                .padding(.horizontal, AgentFlowSpace.u3)
                                                .padding(.vertical, AgentFlowSpace.u1_5)
                                                .frame(minWidth: AgentFlowComponentSize.avatarMd * 3, alignment: .leading)
                                                .background(rowIndex.isMultiple(of: 2) ? palette.bg : palette.s1)
                                                .border(palette.line, width: AgentFlowBorder.hairline)
                                        }
                                    }
                                }
                            }
                            .padding(AgentFlowSpace.u3)
                        }
                    } else {
                        ScrollView {
                            FileViewerJsonNodeView(label: "root", node: root, initiallyExpanded: true)
                                .padding(AgentFlowSpace.u4)
                        }
                    }
                }
            )
        }
    }

    private func selectableTextViewer(
        _ text: String,
        showLineNumbers: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let snapshot = viewModel.textSearchSnapshot(for: text)
        let lines = snapshot.lines
        let matchedLines = snapshot.matchedLines
        let activeMatchLine = snapshot.activeMatchLine

        return VStack(spacing: 0) {
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: AgentFlowComponentSize.iconSm))
                    .foregroundStyle(palette.fg3)
                TextField("문서 안에서 찾기", text: $viewModel.findQuery)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg)
                    .autocorrectionDisabled()
                if let activeMatchPosition = snapshot.activeMatchPosition, !matchedLines.isEmpty {
                    Text("\(activeMatchPosition + 1)/\(matchedLines.count)")
                        .font(AgentFlowFont.monoXxs)
                        .foregroundStyle(palette.fg3)
                    Button {
                        viewModel.stepToPreviousMatch()
                    } label: {
                        Image(systemName: "chevron.up")
                            .font(.system(size: AgentFlowComponentSize.iconSm))
                    }
                    .buttonStyle(.plain)
                    Button {
                        viewModel.stepToNextMatch()
                    } label: {
                        Image(systemName: "chevron.down")
                            .font(.system(size: AgentFlowComponentSize.iconSm))
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u2)
            .background(palette.s1)

            Rectangle()
                .fill(palette.line)
                .frame(height: AgentFlowBorder.hairline)

            ScrollView([.vertical, .horizontal]) {
                LazyVStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    ForEach(lines.indices, id: \.self) { index in
                        let line = lines[index]
                        let isMatched = activeMatchLine == index
                        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                            if showLineNumbers {
                                Text(verbatim: "\(index + 1)")
                                    .font(AgentFlowFont.monoXxs)
                                    .foregroundStyle(palette.fg4)
                                    .frame(minWidth: AgentFlowComponentSize.controlSm, alignment: .trailing)
                            }
                            Text(verbatim: line.isEmpty ? " " : line)
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg)
                                .textSelection(.enabled)
                        }
                        .padding(.horizontal, AgentFlowSpace.u2)
                        .padding(.vertical, AgentFlowSpace.u0_5)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(isMatched ? palette.sel : Color.clear)
                    }
                }
                .padding(.vertical, AgentFlowSpace.u2)
            }
        }
    }

    private func stateNotice(
        icon: String,
        title: String,
        detail: String,
        tint: Color,
        palette: AgentFlowPalette
    ) -> some View {
        VStack(spacing: AgentFlowSpace.u2) {
            Image(systemName: icon)
                .font(.system(size: AgentFlowComponentSize.iconLg))
                .foregroundStyle(tint)
            Text(verbatim: title)
                .font(AgentFlowFont.title)
                .foregroundStyle(palette.fg)
                .multilineTextAlignment(.center)
            if !detail.isEmpty {
                Text(verbatim: detail)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .multilineTextAlignment(.center)
            }
        }
        .padding(AgentFlowSpace.u5)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func symbolName(for kind: ViewerKind) -> String {
        switch kind {
        case .image: return "photo"
        case .svg: return "scribble.variable"
        case .markdown: return "doc.text"
        case .html: return "globe"
        case .code: return "chevron.left.forwardslash.chevron.right"
        case .json: return "curlybraces"
        case .csv: return "tablecells"
        case .pdf: return "doc.richtext"
        case .audio: return "waveform"
        case .video: return "film"
        case .binary: return "doc"
        case .executable: return "exclamationmark.triangle"
        }
    }

    private func decodedImage(from data: Data) -> Image? {
        #if canImport(UIKit)
        return UIImage(data: data).map { Image(uiImage: $0) }
        #elseif canImport(AppKit)
        return NSImage(data: data).map { Image(nsImage: $0) }
        #else
        return nil
        #endif
    }
}

private struct FileViewerJsonNodeView: View {
    @Environment(\.colorScheme) private var colorScheme
    let label: String
    let node: FileViewerJsonNode
    @State private var isExpanded: Bool

    init(label: String, node: FileViewerJsonNode, initiallyExpanded: Bool = false) {
        self.label = label
        self.node = node
        _isExpanded = State(initialValue: initiallyExpanded)
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        switch node {
        case .object(let entries):
            DisclosureGroup(isExpanded: $isExpanded) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    ForEach(Array(entries.enumerated()), id: \.offset) { _, entry in
                        FileViewerJsonNodeView(label: entry.key, node: entry.value)
                    }
                }
                .padding(.leading, AgentFlowSpace.u3)
            } label: {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Text(verbatim: label)
                        .font(AgentFlowFont.monoSmall.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text(verbatim: node.summaryText)
                        .font(AgentFlowFont.monoXxs)
                        .foregroundStyle(palette.fg3)
                }
            }
        case .array(let items):
            DisclosureGroup(isExpanded: $isExpanded) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                        FileViewerJsonNodeView(label: "[\(index)]", node: item)
                    }
                }
                .padding(.leading, AgentFlowSpace.u3)
            } label: {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Text(verbatim: label)
                        .font(AgentFlowFont.monoSmall.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text(verbatim: node.summaryText)
                        .font(AgentFlowFont.monoXxs)
                        .foregroundStyle(palette.fg3)
                }
            }
        case .string, .number, .bool, .null:
            HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                Text(verbatim: "\(label):")
                    .font(AgentFlowFont.monoSmall.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Text(verbatim: node.summaryText)
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg2)
                    .textSelection(.enabled)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

private struct SandboxedStaticHtmlView: View {
    @Environment(\.colorScheme) private var colorScheme
    let html: String
    let fallbackSource: String
    @State private var ruleCompileFailed = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        #if canImport(WebKit)
        if ruleCompileFailed {
            ScrollView {
                Text(verbatim: fallbackSource)
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(AgentFlowSpace.u3)
            }
        } else {
            StaticWKWebViewWrapper(html: html, onSetupFailed: {
                ruleCompileFailed = true
            })
        }
        #else
        ScrollView {
            Text(verbatim: fallbackSource)
                .font(AgentFlowFont.monoSmall)
                .foregroundStyle(palette.fg)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(AgentFlowSpace.u3)
        }
        #endif
    }
}

let staticHtmlBlockRulesJSON = """
[
  {
    "trigger": {
      "url-filter": ".*",
      "resource-type": ["script", "stylesheet", "font", "media", "raw", "popup"]
    },
    "action": {
      "type": "block"
    }
  },
  {
    "trigger": {
      "url-filter": "^https?:"
    },
    "action": {
      "type": "block"
    }
  },
  {
    "trigger": {
      "url-filter": "^wss?:"
    },
    "action": {
      "type": "block"
    }
  },
  {
    "trigger": {
      "url-filter": "^ftp:"
    },
    "action": {
      "type": "block"
    }
  },
  {
    "trigger": {
      "url-filter": "^file:"
    },
    "action": {
      "type": "block"
    }
  }
]
"""

#if canImport(WebKit)

private final class StaticHtmlNavigationDelegate: NSObject, WKNavigationDelegate {
    private var allowedInitialLoad = true

    func resetForInitialLoad() {
        allowedInitialLoad = true
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationAction: WKNavigationAction,
        decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void
    ) {
        let urlString = navigationAction.request.url?.absoluteString ?? ""
        if allowedInitialLoad && navigationAction.navigationType == .other && (urlString == "about:blank" || urlString.isEmpty) {
            allowedInitialLoad = false
            decisionHandler(.allow)
            return
        }
        decisionHandler(.cancel)
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationResponse: WKNavigationResponse,
        decisionHandler: @escaping @MainActor (WKNavigationResponsePolicy) -> Void
    ) {
        decisionHandler(.cancel)
    }
}

private final class StaticHtmlUIDelegate: NSObject, WKUIDelegate {
    func webView(
        _ webView: WKWebView,
        createWebViewWith configuration: WKWebViewConfiguration,
        for navigationAction: WKNavigationAction,
        windowFeatures: WKWindowFeatures
    ) -> WKWebView? {
        nil
    }
}

@MainActor
private final class StaticWKWebViewCoordinator {
    let navigationDelegate = StaticHtmlNavigationDelegate()
    let uiDelegate = StaticHtmlUIDelegate()
    var lastLoadedHTML: String?
    var contentRuleList: WKContentRuleList?

    func configureAndLoad(_ webView: WKWebView, html: String, onSetupFailed: @escaping @MainActor () -> Void) {
        guard lastLoadedHTML != html else { return }
        lastLoadedHTML = html
        let controller = webView.configuration.userContentController
        controller.removeAllContentRuleLists()
        controller.removeAllUserScripts()

        if let existing = contentRuleList {
            controller.add(existing)
            navigationDelegate.resetForInitialLoad()
            webView.loadHTMLString(html, baseURL: nil)
            return
        }

        WKContentRuleListStore.default().compileContentRuleList(
            forIdentifier: "af.file-viewer.static-block.v2",
            encodedContentRuleList: staticHtmlBlockRulesJSON
        ) { [weak self, weak webView] ruleList, error in
            Task { @MainActor in
                guard let self, let webView else { return }
                guard error == nil, let ruleList else {
                    if self.lastLoadedHTML == html {
                        onSetupFailed()
                    }
                    return
                }
                self.contentRuleList = ruleList
                guard self.lastLoadedHTML == html else { return }
                let ucc = webView.configuration.userContentController
                ucc.removeAllContentRuleLists()
                ucc.add(ruleList)
                self.navigationDelegate.resetForInitialLoad()
                webView.loadHTMLString(html, baseURL: nil)
            }
        }
    }

    static func makeWebView(coordinator: StaticWKWebViewCoordinator) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.defaultWebpagePreferences.allowsContentJavaScript = false
        config.preferences.isFraudulentWebsiteWarningEnabled = false
        let webView = WKWebView(frame: .zero, configuration: config)
        webView.navigationDelegate = coordinator.navigationDelegate
        webView.uiDelegate = coordinator.uiDelegate
        return webView
    }
}

#if canImport(UIKit)
private struct StaticWKWebViewWrapper: UIViewRepresentable {
    let html: String
    let onSetupFailed: @MainActor () -> Void

    func makeCoordinator() -> StaticWKWebViewCoordinator {
        StaticWKWebViewCoordinator()
    }

    func makeUIView(context: Context) -> WKWebView {
        StaticWKWebViewCoordinator.makeWebView(coordinator: context.coordinator)
    }

    func updateUIView(_ webView: WKWebView, context: Context) {
        context.coordinator.configureAndLoad(webView, html: html, onSetupFailed: onSetupFailed)
    }
}
#else
private struct StaticWKWebViewWrapper: NSViewRepresentable {
    let html: String
    let onSetupFailed: @MainActor () -> Void

    func makeCoordinator() -> StaticWKWebViewCoordinator {
        StaticWKWebViewCoordinator()
    }

    func makeNSView(context: Context) -> WKWebView {
        StaticWKWebViewCoordinator.makeWebView(coordinator: context.coordinator)
    }

    func updateNSView(_ webView: WKWebView, context: Context) {
        context.coordinator.configureAndLoad(webView, html: html, onSetupFailed: onSetupFailed)
    }
}
#endif
#endif

#if canImport(PDFKit)
#if canImport(UIKit)
private struct FileViewerPDFView: UIViewRepresentable {
    let url: URL

    func makeUIView(context: Context) -> PDFView {
        let view = PDFView()
        view.autoScales = true
        view.displayMode = .singlePageContinuous
        view.displayDirection = .vertical
        view.document = PDFDocument(url: url)
        return view
    }

    func updateUIView(_ uiView: PDFView, context: Context) {
        if uiView.document?.documentURL != url {
            uiView.document = PDFDocument(url: url)
        }
    }
}
#else
private struct FileViewerPDFView: NSViewRepresentable {
    let url: URL

    func makeNSView(context: Context) -> PDFView {
        let view = PDFView()
        view.autoScales = true
        view.displayMode = .singlePageContinuous
        view.displayDirection = .vertical
        view.document = PDFDocument(url: url)
        return view
    }

    func updateNSView(_ nsView: PDFView, context: Context) {
        if nsView.document?.documentURL != url {
            nsView.document = PDFDocument(url: url)
        }
    }
}
#endif
#endif

#if canImport(AVKit)
private struct FileViewerMediaPlayerView: View {
    let url: URL
    @State private var player: AVPlayer?

    var body: some View {
        Group {
            if let player {
                VideoPlayer(player: player)
            } else {
                ProgressView()
            }
        }
        .onAppear {
            if player == nil {
                player = AVPlayer(url: url)
            }
        }
        .onChange(of: url) { _, newURL in
            player?.pause()
            player?.replaceCurrentItem(with: AVPlayerItem(url: newURL))
        }
        .onDisappear {
            player?.pause()
            player?.replaceCurrentItem(with: nil)
            player = nil
        }
    }
}
#endif

#if canImport(QuickLook) && os(iOS)
private struct FileViewerQuickLookSheet: UIViewControllerRepresentable {
    let url: URL
    let onDismiss: () -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(url: url, onDismiss: onDismiss)
    }

    func makeUIViewController(context: Context) -> UINavigationController {
        let ql = QLPreviewController()
        ql.dataSource = context.coordinator
        ql.delegate = context.coordinator
        let nav = UINavigationController(rootViewController: ql)
        ql.navigationItem.leftBarButtonItem = UIBarButtonItem(
            barButtonSystemItem: .done,
            target: context.coordinator,
            action: #selector(Coordinator.dismissTapped)
        )
        return nav
    }

    func updateUIViewController(_ uiViewController: UINavigationController, context: Context) {
        context.coordinator.url = url
        if let ql = uiViewController.viewControllers.first as? QLPreviewController {
            ql.reloadData()
        }
    }

    static func dismantleUIViewController(_ uiViewController: UINavigationController, coordinator: Coordinator) {
        if let ql = uiViewController.viewControllers.first as? QLPreviewController {
            ql.dataSource = nil
            ql.delegate = nil
        }
    }

    @MainActor
    final class Coordinator: NSObject, QLPreviewControllerDataSource, QLPreviewControllerDelegate {
        var url: URL
        let onDismiss: () -> Void

        init(url: URL, onDismiss: @escaping () -> Void) {
            self.url = url
            self.onDismiss = onDismiss
        }

        func numberOfPreviewItems(in controller: QLPreviewController) -> Int {
            1
        }

        func previewController(_ controller: QLPreviewController, previewItemAt index: Int) -> any QLPreviewItem {
            url as NSURL
        }

        nonisolated func previewController(_ controller: QLPreviewController, editingModeFor previewItem: any QLPreviewItem) -> QLPreviewItemEditingMode {
            .disabled
        }

        @objc func dismissTapped() {
            onDismiss()
        }
    }
}
#endif

#if canImport(UIKit)
private struct FileViewerActivityShareSheet: UIViewControllerRepresentable {
    let url: URL
    let onFinish: () -> Void

    func makeUIViewController(context: Context) -> UIActivityViewController {
        let controller = UIActivityViewController(activityItems: [url], applicationActivities: nil)
        controller.completionWithItemsHandler = { _, _, _, _ in
            onFinish()
        }
        return controller
    }

    func updateUIViewController(_ uiViewController: UIActivityViewController, context: Context) {}
}
#endif
