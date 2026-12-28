import AgentFlowDomain
import Observation
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

public struct MediaLightboxLoadResult: Sendable, Equatable {
    public let data: Data
    public let etag: String?
    public let mimeType: String?
    public let filename: String?

    public init(
        data: Data,
        etag: String? = nil,
        mimeType: String? = nil,
        filename: String? = nil
    ) {
        self.data = data
        self.etag = etag
        self.mimeType = mimeType
        self.filename = filename
    }
}

public struct MediaLightboxItem: Identifiable, Sendable, Equatable {
    public let id: String
    public let filename: String
    public let caption: String?
    public let imageData: Data?
    public let mimeType: String?
    public let etag: String?

    public init(
        id: String,
        filename: String,
        caption: String? = nil,
        imageData: Data? = nil,
        mimeType: String? = nil,
        etag: String? = nil
    ) {
        self.id = id
        self.filename = filename
        self.caption = caption
        self.imageData = imageData
        self.mimeType = mimeType
        self.etag = etag
    }

    func strippingCachedContentAndEtag() -> MediaLightboxItem {
        MediaLightboxItem(
            id: id,
            filename: filename,
            caption: caption,
            imageData: nil,
            mimeType: mimeType,
            etag: nil
        )
    }

    func updatingMetadata(filename: String?, mimeType: String?, etag: String?) -> MediaLightboxItem {
        MediaLightboxItem(
            id: id,
            filename: filename ?? self.filename,
            caption: caption,
            imageData: imageData,
            mimeType: mimeType ?? self.mimeType,
            etag: etag ?? self.etag
        )
    }
}

@MainActor
@Observable
final class MediaLightboxController {
    struct ExportShareItem: Identifiable {
        let id = UUID()
        let url: URL
    }

    private let loadData: (@MainActor (MediaLightboxItem) async throws -> Data)?
    private let loadResult: (@MainActor (MediaLightboxItem, Bool) async throws -> MediaLightboxLoadResult)?
    private let allowExport: Bool
    private let onForbidden: (@MainActor () -> Void)?
    private let injectedTempManager: FileViewerTempFileManager?

    private(set) var items: [MediaLightboxItem]
    private(set) var preloadedImages: [String: Image]
    var currentIndex: Int
    var zoomScale: CGFloat = FileViewerGalleryBounds.minZoom
    var horizontalDrag: CGFloat = 0
    private(set) var resolvedData: [String: Data] = [:]
    private(set) var loadError: String?
    private(set) var loadErrorKind: FileViewerErrorKind?
    private(set) var isForbidden = false
    private(set) var isLoading = false
    var shareRequest: ExportShareItem?
    private(set) var shareError: String?
    private(set) var activeGeneration: UInt64 = 0
    private(set) var shareGeneration: UInt64 = 0
    private(set) var ownedExportURLs: Set<URL> = []
    private var fallbackTempManager: FileViewerTempFileManager?
    #if canImport(UIKit)
    let imageCache = LightboxImageCache()
    #endif

    init(
        items: [MediaLightboxItem],
        initialIndex: Int = 0,
        preloadedImages: [String: Image] = [:],
        loadData: (@MainActor (MediaLightboxItem) async throws -> Data)? = nil,
        loadResult: (@MainActor (MediaLightboxItem, Bool) async throws -> MediaLightboxLoadResult)? = nil,
        allowExport: Bool = false,
        tempManager: FileViewerTempFileManager? = nil,
        onForbidden: (@MainActor () -> Void)? = nil
    ) {
        self.items = items
        self.preloadedImages = preloadedImages
        self.loadData = loadData
        self.loadResult = loadResult
        self.allowExport = allowExport
        self.injectedTempManager = tempManager
        self.onForbidden = onForbidden
        self.currentIndex = FileViewerGalleryBounds.clampIndex(initialIndex, count: items.count)
    }

    var activeTempManager: FileViewerTempFileManager? {
        injectedTempManager ?? fallbackTempManager
    }

    private func ensureTempManager() -> FileViewerTempFileManager {
        if let injectedTempManager { return injectedTempManager }
        if let fallbackTempManager { return fallbackTempManager }
        let created = FileViewerTempFileManager(sweepStaleOnInit: false)
        fallbackTempManager = created
        return created
    }

    var currentItem: MediaLightboxItem? {
        guard !items.isEmpty else { return nil }
        return items[FileViewerGalleryBounds.clampIndex(currentIndex, count: items.count)]
    }

    var isZoomed: Bool {
        zoomScale > FileViewerGalleryBounds.minZoom + 0.01
    }

    var canShowPrevious: Bool {
        items.count > 1 && currentIndex > 0
    }

    var canShowNext: Bool {
        items.count > 1 && currentIndex < items.count - 1
    }

    var hasLoader: Bool {
        loadResult != nil || loadData != nil
    }

    func selectIndex(_ next: Int) {
        let clamped = FileViewerGalleryBounds.clampIndex(next, count: items.count)
        guard clamped != currentIndex else { return }
        currentIndex = clamped
        activeGeneration &+= 1
        shareGeneration &+= 1
        zoomScale = FileViewerGalleryBounds.minZoom
        horizontalDrag = 0
        isLoading = false
        loadError = nil
        loadErrorKind = nil
        shareError = nil
    }

    func stepSlide(_ delta: Int) {
        guard !isZoomed else { return }
        let next = FileViewerGalleryBounds.stepIndex(currentIndex, delta: delta, count: items.count)
        if next != currentIndex {
            selectIndex(next)
        }
    }

    func handleDisappear() {
        activeGeneration &+= 1
        shareGeneration &+= 1
        isLoading = false
        #if canImport(UIKit)
        imageCache.removeAll()
        #endif
        cleanupAllOwnedExports()
    }

    func finishShare(item: ExportShareItem) {
        activeTempManager?.cleanupExportCopy(item.url)
        ownedExportURLs.remove(item.url)
        if shareRequest?.id == item.id {
            shareRequest = nil
        }
    }

    private func cleanupAllOwnedExports() {
        if let url = shareRequest?.url {
            activeTempManager?.cleanupExportCopy(url)
            ownedExportURLs.remove(url)
            shareRequest = nil
        }
        let remaining = ownedExportURLs
        ownedExportURLs.removeAll()
        for url in remaining {
            activeTempManager?.cleanupExportCopy(url)
        }
    }

    static func classifyError(_ error: Error) -> FileViewerError {
        if let viewerError = error as? FileViewerError {
            return viewerError
        }
        if let domainError = error as? DomainError {
            switch domainError {
            case .unauthorized:
                return FileViewerError.fromHTTPStatus(401, code: "unauthorized", message: nil)
            case .serverRefused(let code, let message):
                let lower = code.lowercased()
                if lower.contains("forbidden") || lower.contains("unauthorized") || lower == "http_401" || lower == "http_403" || lower == "401" || lower == "403" {
                    return FileViewerError.fromHTTPStatus(403, code: code, message: message)
                }
                if lower.contains("conflict") || lower.contains("precondition") || lower.contains("changed") || lower == "http_409" || lower == "http_412" {
                    return FileViewerError.fromHTTPStatus(409, code: code, message: message)
                }
                return FileViewerError(kind: .network(message), code: code, message: message)
            default:
                return FileViewerError(kind: .network(domainError.localizedDescription), message: domainError.localizedDescription)
            }
        }
        return FileViewerError(kind: .network(error.localizedDescription), message: error.localizedDescription)
    }

    func applyForbiddenState() {
        let wasForbidden = isForbidden
        isForbidden = true
        activeGeneration &+= 1
        shareGeneration &+= 1
        items = items.map { $0.strippingCachedContentAndEtag() }
        resolvedData.removeAll()
        preloadedImages.removeAll()
        #if canImport(UIKit)
        imageCache.removeAll()
        #endif
        cleanupAllOwnedExports()
        loadError = nil
        loadErrorKind = .forbidden
        shareError = nil
        isLoading = false
        if let onForbidden, !wasForbidden {
            onForbidden()
        } else if onForbidden == nil {
            activeTempManager?.cleanupAll()
        }
    }

    private func fetchPayload(for item: MediaLightboxItem, forceReload: Bool) async throws -> MediaLightboxLoadResult {
        if let loadResult {
            return try await loadResult(item, forceReload)
        }
        guard let loadData else {
            throw FileViewerError(kind: .unsupported, message: "이미지를 불러올 수 없어요")
        }
        let data = try await loadData(item)
        return MediaLightboxLoadResult(data: data)
    }

    private func updateItemMetadata(id: String, with result: MediaLightboxLoadResult) {
        guard let idx = items.firstIndex(where: { $0.id == id }) else { return }
        items[idx] = items[idx].updatingMetadata(
            filename: result.filename,
            mimeType: result.mimeType,
            etag: result.etag
        )
    }

    func reloadCurrentItem() async {
        guard !isForbidden, let item = currentItem else { return }
        let idx = FileViewerGalleryBounds.clampIndex(currentIndex, count: items.count)
        shareGeneration &+= 1
        if let old = shareRequest?.url {
            activeTempManager?.cleanupExportCopy(old)
            ownedExportURLs.remove(old)
            shareRequest = nil
        }
        shareError = nil
        resolvedData.removeValue(forKey: item.id)
        preloadedImages.removeValue(forKey: item.id)
        #if canImport(UIKit)
        imageCache.remove(itemId: item.id)
        #endif
        items[idx] = item.strippingCachedContentAndEtag()
        loadError = nil
        loadErrorKind = nil
        await loadCurrentItemData(forceReload: true)
    }

    func loadCurrentItemData(forceReload: Bool = false) async {
        guard !isForbidden, let item = currentItem else { return }
        if !forceReload && (item.imageData != nil || resolvedData[item.id] != nil || preloadedImages[item.id] != nil) {
            loadError = nil
            loadErrorKind = nil
            return
        }
        guard hasLoader else { return }
        let requestItem = forceReload ? item.strippingCachedContentAndEtag() : item
        if forceReload, let idx = items.firstIndex(where: { $0.id == item.id }) {
            items[idx] = requestItem
        }
        activeGeneration &+= 1
        let expectedGen = activeGeneration
        let expectedId = item.id
        isLoading = true
        loadError = nil
        loadErrorKind = nil
        do {
            let result = try await fetchPayload(for: requestItem, forceReload: forceReload)
            guard !Task.isCancelled, !isForbidden, activeGeneration == expectedGen, currentItem?.id == expectedId else { return }
            resolvedData[expectedId] = result.data
            updateItemMetadata(id: expectedId, with: result)
            isLoading = false
        } catch is CancellationError {
            if activeGeneration == expectedGen {
                isLoading = false
            }
            return
        } catch {
            let classified = Self.classifyError(error)
            if classified.kind == .forbidden {
                applyForbiddenState()
                return
            }
            guard !Task.isCancelled, !isForbidden, activeGeneration == expectedGen, currentItem?.id == expectedId else { return }
            loadErrorKind = classified.kind
            loadError = classified.message
            isLoading = false
        }
    }

    func prepareShare() async {
        guard allowExport, !isForbidden, let item = currentItem else { return }
        shareError = nil
        shareGeneration &+= 1
        let expectedShareGen = shareGeneration
        let expectedId = item.id
        let bytes: Data
        if let existing = item.imageData ?? resolvedData[item.id] {
            bytes = existing
        } else if hasLoader {
            do {
                let result = try await fetchPayload(for: item, forceReload: false)
                guard !Task.isCancelled, !isForbidden, shareGeneration == expectedShareGen, currentItem?.id == expectedId else {
                    return
                }
                resolvedData[expectedId] = result.data
                updateItemMetadata(id: expectedId, with: result)
                bytes = result.data
            } catch is CancellationError {
                return
            } catch {
                let classified = Self.classifyError(error)
                if classified.kind == .forbidden {
                    applyForbiddenState()
                    return
                }
                guard !Task.isCancelled, !isForbidden, shareGeneration == expectedShareGen, currentItem?.id == expectedId else {
                    return
                }
                if classified.kind == .changed {
                    loadErrorKind = .changed
                    loadError = classified.message
                } else {
                    shareError = "공유할 파일을 준비하지 못했어요"
                }
                return
            }
        } else {
            shareError = "공유할 파일 데이터가 없어요"
            return
        }

        guard !Task.isCancelled, !isForbidden, shareGeneration == expectedShareGen, currentItem?.id == expectedId else {
            return
        }
        do {
            let manager = ensureTempManager()
            if let old = shareRequest?.url {
                manager.cleanupExportCopy(old)
                ownedExportURLs.remove(old)
            }
            let exportURL = try manager.createExportCopy(data: bytes, filename: item.filename)
            guard !Task.isCancelled, !isForbidden, shareGeneration == expectedShareGen, currentItem?.id == expectedId else {
                manager.cleanupExportCopy(exportURL)
                return
            }
            ownedExportURLs.insert(exportURL)
            #if os(iOS)
            shareRequest = ExportShareItem(url: exportURL)
            #else
            manager.cleanupExportCopy(exportURL)
            ownedExportURLs.remove(exportURL)
            #endif
        } catch {
            shareError = "임시 공유 파일을 만들지 못했어요"
        }
    }
}

public struct MediaLightbox: View {
    private let allowExport: Bool
    private let onDismiss: () -> Void
    @State private var controller: MediaLightboxController

    public init(
        items: [MediaLightboxItem],
        initialIndex: Int = 0,
        preloadedImages: [String: Image] = [:],
        loadData: (@MainActor (MediaLightboxItem) async throws -> Data)? = nil,
        loadResult: (@MainActor (MediaLightboxItem, Bool) async throws -> MediaLightboxLoadResult)? = nil,
        allowExport: Bool = false,
        tempManager: FileViewerTempFileManager? = nil,
        onForbidden: (@MainActor () -> Void)? = nil,
        onDismiss: @escaping () -> Void
    ) {
        self.allowExport = allowExport
        self.onDismiss = onDismiss
        _controller = State(initialValue: MediaLightboxController(
            items: items,
            initialIndex: initialIndex,
            preloadedImages: preloadedImages,
            loadData: loadData,
            loadResult: loadResult,
            allowExport: allowExport,
            tempManager: tempManager,
            onForbidden: onForbidden
        ))
    }

    public var body: some View {
        @Bindable var controller = controller
        let stage = AgentFlowPalette.dark
        GeometryReader { geometry in
            ZStack(alignment: .top) {
                stage.sunk.ignoresSafeArea()

                if let item = controller.currentItem {
                    mediaStage(item: item, stage: stage, viewportWidth: geometry.size.width)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .contentShape(Rectangle())
                        .simultaneousGesture(swipeGesture(viewportWidth: geometry.size.width))
                } else {
                    Text("표시할 미디어가 없어요")
                        .font(AgentFlowFont.body)
                        .foregroundStyle(stage.fg3)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }

                if controller.items.count > 1 {
                    navigationOverlay(stage: stage)
                }

                topBar(stage: stage)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(stage.sunk.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-media-lightbox")
        .task(id: controller.currentItem?.id ?? "") {
            await controller.loadCurrentItemData()
        }
        .onDisappear {
            controller.handleDisappear()
        }
        #if os(iOS)
        .toolbar(.hidden, for: .tabBar)
        .toolbar(.hidden, for: .navigationBar)
        .statusBarHidden(false)
        .sheet(item: $controller.shareRequest) { item in
            LightboxActivityShareSheet(url: item.url) {
                controller.finishShare(item: item)
            }
        }
        #endif
    }

    private func topBar(stage: AgentFlowPalette) -> some View {
        let titleText: String = {
            guard let item = controller.currentItem else { return "" }
            return FileViewerGalleryBounds.indicatorText(
                filename: item.filename,
                index: controller.currentIndex,
                count: controller.items.count,
                maxCharacters: 24
            )
        }()

        return HStack(spacing: AgentFlowSpace.u2) {
            Button(action: onDismiss) {
                Image(systemName: "chevron.backward")
                    .font(.system(size: AgentFlowComponentSize.iconLg, weight: .semibold))
                    .foregroundStyle(stage.fg)
                    .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .keyboardShortcut(.cancelAction)
            .accessibilityLabel("닫기")
            .accessibilityIdentifier("media-lightbox-close")

            Text(verbatim: titleText)
                .font(AgentFlowFont.title)
                .foregroundStyle(stage.fg)
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier("media-lightbox-title")

            if allowExport, !controller.isForbidden, controller.currentItem != nil {
                Button {
                    Task { await controller.prepareShare() }
                } label: {
                    Image(systemName: "square.and.arrow.up")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                        .foregroundStyle(stage.fg)
                        .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("공유")
                .accessibilityIdentifier("media-lightbox-share")
            } else {
                Spacer()
                    .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u2)
        .padding(.vertical, AgentFlowSpace.u1)
        .background(
            LinearGradient(
                colors: [stage.sunk.opacity(0.88), stage.sunk.opacity(0.0)],
                startPoint: .top,
                endPoint: .bottom
            )
            .ignoresSafeArea(edges: .top)
        )
    }

    @ViewBuilder
    private func navigationOverlay(stage: AgentFlowPalette) -> some View {
        HStack {
            if controller.canShowPrevious {
                Button {
                    controller.stepSlide(-1)
                } label: {
                    Image(systemName: "chevron.backward")
                        .font(.system(size: AgentFlowComponentSize.iconLg, weight: .semibold))
                        .foregroundStyle(stage.fg)
                        .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                        .background(Circle().fill(stage.s2.opacity(0.75)))
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .keyboardShortcut(.leftArrow, modifiers: [])
                .accessibilityLabel("이전 파일")
                .accessibilityIdentifier("media-lightbox-prev")
            } else {
                Spacer()
                    .frame(width: AgentFlowComponentSize.controlMd)
            }

            Spacer()

            if controller.canShowNext {
                Button {
                    controller.stepSlide(1)
                } label: {
                    Image(systemName: "chevron.forward")
                        .font(.system(size: AgentFlowComponentSize.iconLg, weight: .semibold))
                        .foregroundStyle(stage.fg)
                        .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                        .background(Circle().fill(stage.s2.opacity(0.75)))
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .keyboardShortcut(.rightArrow, modifiers: [])
                .accessibilityLabel("다음 파일")
                .accessibilityIdentifier("media-lightbox-next")
            } else {
                Spacer()
                    .frame(width: AgentFlowComponentSize.controlMd)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .frame(maxHeight: .infinity, alignment: .center)
    }

    @ViewBuilder
    private func mediaStage(
        item: MediaLightboxItem,
        stage: AgentFlowPalette,
        viewportWidth: CGFloat
    ) -> some View {
        @Bindable var controller = controller
        let data = controller.isForbidden ? nil : (item.imageData ?? controller.resolvedData[item.id])
        let preloaded = controller.isForbidden ? nil : controller.preloadedImages[item.id]
        ZStack(alignment: .bottom) {
            Group {
                if controller.isForbidden {
                    VStack(spacing: AgentFlowSpace.u2) {
                        Image(systemName: "lock.slash")
                            .font(.system(size: AgentFlowComponentSize.iconLg))
                            .foregroundStyle(stage.failed)
                        Text("이 파일을 볼 권한이 없어요")
                            .font(AgentFlowFont.title)
                            .foregroundStyle(stage.fg)
                            .multilineTextAlignment(.center)
                        Text("캐시된 이미지를 모두 지웠어요.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(stage.fg2)
                            .multilineTextAlignment(.center)
                    }
                    .padding(AgentFlowSpace.u4)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .accessibilityIdentifier("media-lightbox-forbidden")
                } else if controller.loadErrorKind == .changed, let loadError = controller.loadError {
                    VStack(spacing: AgentFlowSpace.u3) {
                        Image(systemName: "arrow.clockwise.circle")
                            .font(.system(size: AgentFlowComponentSize.iconLg))
                            .foregroundStyle(stage.needs)
                        Text(loadError)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(stage.fg2)
                            .multilineTextAlignment(.center)
                        Button("다시 불러오기") {
                            Task { await controller.reloadCurrentItem() }
                        }
                        .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
                        .accessibilityIdentifier("media-lightbox-reload")
                    }
                    .padding(AgentFlowSpace.u4)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if let data {
                    #if canImport(UIKit)
                    LightboxZoomableImage(
                        itemId: item.id,
                        data: data,
                        fallbackImage: preloaded,
                        imageCache: controller.imageCache,
                        zoomScale: $controller.zoomScale
                    )
                    #else
                    LightboxZoomableImage(
                        itemId: item.id,
                        data: data,
                        fallbackImage: preloaded,
                        zoomScale: $controller.zoomScale
                    )
                    #endif
                } else if let preloaded {
                    #if canImport(UIKit)
                    LightboxZoomableImage(
                        itemId: item.id,
                        data: nil,
                        fallbackImage: preloaded,
                        imageCache: controller.imageCache,
                        zoomScale: $controller.zoomScale
                    )
                    #else
                    LightboxZoomableImage(
                        itemId: item.id,
                        data: nil,
                        fallbackImage: preloaded,
                        zoomScale: $controller.zoomScale
                    )
                    #endif
                } else if controller.isLoading {
                    ProgressView()
                        .tint(stage.fg)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if let loadError = controller.loadError {
                    VStack(spacing: AgentFlowSpace.u2) {
                        Image(systemName: "exclamationmark.triangle")
                            .font(.system(size: AgentFlowComponentSize.iconLg))
                            .foregroundStyle(stage.failed)
                        Text(loadError)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(stage.fg2)
                            .multilineTextAlignment(.center)
                    }
                    .padding(AgentFlowSpace.u4)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    Text("이미지를 불러올 수 없어요")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(stage.fg3)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .offset(x: controller.isZoomed ? 0 : controller.horizontalDrag)
            .accessibilityAction(named: "화면에 맞추기") {
                controller.zoomScale = FileViewerGalleryBounds.minZoom
            }

            if !controller.isForbidden, let caption = item.caption, !caption.isEmpty, controller.shareError == nil {
                Text(verbatim: caption)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(stage.fg2)
                    .lineLimit(2)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.vertical, AgentFlowSpace.u2)
                    .frame(maxWidth: .infinity)
                    .background(stage.sunk.opacity(0.72))
            } else if let shareError = controller.shareError {
                Text(verbatim: shareError)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(stage.failed)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.vertical, AgentFlowSpace.u2)
                    .frame(maxWidth: .infinity)
                    .background(stage.sunk.opacity(0.85))
            }
        }
        .frame(width: viewportWidth)
    }

    private func swipeGesture(viewportWidth: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 16)
            .onChanged { value in
                guard !controller.isZoomed else {
                    controller.horizontalDrag = 0
                    return
                }
                if abs(value.translation.width) > abs(value.translation.height) {
                    controller.horizontalDrag = value.translation.width
                }
            }
            .onEnded { value in
                defer { controller.horizontalDrag = 0 }
                guard FileViewerGalleryBounds.canSwipeSlide(
                    zoomScale: controller.zoomScale,
                    horizontalDrag: value.translation.width,
                    verticalDrag: value.translation.height,
                    viewportWidth: viewportWidth
                ) else {
                    return
                }
                if value.translation.width < 0 {
                    controller.stepSlide(1)
                } else {
                    controller.stepSlide(-1)
                }
            }
    }
}

#if canImport(UIKit)
@MainActor
final class LightboxImageCache {
    private struct Entry {
        let data: Data
        let image: UIImage
    }

    private var entries: [String: Entry] = [:]

    func image(for itemId: String, data: Data) -> UIImage? {
        if let cached = entries[itemId], cached.data == data {
            return cached.image
        }
        guard let decoded = UIImage(data: data) else {
            return nil
        }
        entries[itemId] = Entry(data: data, image: decoded)
        return decoded
    }

    func remove(itemId: String) {
        entries.removeValue(forKey: itemId)
    }

    func removeAll() {
        entries.removeAll()
    }
}
#endif

private struct LightboxZoomableImage: View {
    let itemId: String
    let data: Data?
    let fallbackImage: Image?
    #if canImport(UIKit)
    let imageCache: LightboxImageCache
    #endif
    @Binding var zoomScale: CGFloat

    var body: some View {
        #if canImport(UIKit)
        if let data, let uiImage = imageCache.image(for: itemId, data: data) {
            UIKitZoomableImageScrollView(itemId: itemId, image: uiImage, zoomScale: $zoomScale)
        } else {
            fallbackSwiftUIZoom
        }
        #else
        fallbackSwiftUIZoom
        #endif
    }

    @ViewBuilder
    private var fallbackSwiftUIZoom: some View {
        MacFallbackZoomView(
            image: resolvedFallbackImage,
            zoomScale: $zoomScale
        )
        .id(itemId)
    }

    private var resolvedFallbackImage: Image? {
        if let fallbackImage {
            return fallbackImage
        }
        #if canImport(UIKit)
        if let data, let uiImage = imageCache.image(for: itemId, data: data) {
            return Image(uiImage: uiImage)
        }
        #elseif canImport(AppKit)
        if let data, let nsImage = NSImage(data: data) {
            return Image(nsImage: nsImage)
        }
        #endif
        return nil
    }
}

private struct MacFallbackZoomView: View {
    let image: Image?
    @Binding var zoomScale: CGFloat
    @State private var baseZoom: CGFloat = FileViewerGalleryBounds.minZoom
    @State private var panOffset: CGSize = .zero
    @State private var baseOffset: CGSize = .zero

    var body: some View {
        if let image {
            image
                .resizable()
                .scaledToFit()
                .scaleEffect(FileViewerGalleryBounds.clampZoom(zoomScale))
                .offset(zoomScale > FileViewerGalleryBounds.minZoom + 0.01 ? panOffset : .zero)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .clipped()
                .contentShape(Rectangle())
                .onTapGesture(count: 2) {
                    let next = FileViewerGalleryBounds.toggleDoubleTapZoom(zoomScale)
                    zoomScale = next
                    baseZoom = next
                    if next <= FileViewerGalleryBounds.minZoom + 0.01 {
                        panOffset = .zero
                        baseOffset = .zero
                    }
                }
                .gesture(
                    MagnificationGesture()
                        .onChanged { value in
                            let clamped = FileViewerGalleryBounds.clampZoom(baseZoom * value)
                            zoomScale = clamped
                        }
                        .onEnded { _ in
                            baseZoom = FileViewerGalleryBounds.clampZoom(zoomScale)
                            if baseZoom <= FileViewerGalleryBounds.minZoom + 0.01 {
                                panOffset = .zero
                                baseOffset = .zero
                            }
                        }
                )
                .simultaneousGesture(
                    DragGesture()
                        .onChanged { value in
                            guard zoomScale > FileViewerGalleryBounds.minZoom + 0.01 else { return }
                            panOffset = CGSize(
                                width: baseOffset.width + value.translation.width,
                                height: baseOffset.height + value.translation.height
                            )
                        }
                        .onEnded { _ in
                            guard zoomScale > FileViewerGalleryBounds.minZoom + 0.01 else { return }
                            baseOffset = panOffset
                        }
                )
                .onChange(of: zoomScale) { _, newValue in
                    if newValue <= FileViewerGalleryBounds.minZoom + 0.01 {
                        baseZoom = FileViewerGalleryBounds.minZoom
                        panOffset = .zero
                        baseOffset = .zero
                    }
                }
        } else {
            Text("이미지를 해석하지 못했어요")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(AgentFlowPalette.dark.fg3)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

#if canImport(UIKit)
private struct UIKitZoomableImageScrollView: UIViewRepresentable {
    let itemId: String
    let image: UIImage
    @Binding var zoomScale: CGFloat

    func makeCoordinator() -> Coordinator {
        Coordinator(zoomScale: $zoomScale)
    }

    func makeUIView(context: Context) -> UIScrollView {
        let scrollView = UIScrollView()
        scrollView.delegate = context.coordinator
        scrollView.minimumZoomScale = FileViewerGalleryBounds.minZoom
        scrollView.maximumZoomScale = FileViewerGalleryBounds.maxZoom
        scrollView.showsHorizontalScrollIndicator = false
        scrollView.showsVerticalScrollIndicator = false
        scrollView.bouncesZoom = true
        scrollView.backgroundColor = .clear

        let imageView = UIImageView(image: image)
        imageView.contentMode = .scaleAspectFit
        imageView.translatesAutoresizingMaskIntoConstraints = false
        scrollView.addSubview(imageView)

        NSLayoutConstraint.activate([
            imageView.leadingAnchor.constraint(equalTo: scrollView.contentLayoutGuide.leadingAnchor),
            imageView.trailingAnchor.constraint(equalTo: scrollView.contentLayoutGuide.trailingAnchor),
            imageView.topAnchor.constraint(equalTo: scrollView.contentLayoutGuide.topAnchor),
            imageView.bottomAnchor.constraint(equalTo: scrollView.contentLayoutGuide.bottomAnchor),
            imageView.widthAnchor.constraint(equalTo: scrollView.frameLayoutGuide.widthAnchor),
            imageView.heightAnchor.constraint(equalTo: scrollView.frameLayoutGuide.heightAnchor)
        ])

        let doubleTap = UITapGestureRecognizer(target: context.coordinator, action: #selector(Coordinator.handleDoubleTap(_:)))
        doubleTap.numberOfTapsRequired = 2
        scrollView.addGestureRecognizer(doubleTap)

        context.coordinator.scrollView = scrollView
        context.coordinator.imageView = imageView
        context.coordinator.currentItemId = itemId
        return scrollView
    }

    func updateUIView(_ scrollView: UIScrollView, context: Context) {
        if context.coordinator.currentItemId != itemId {
            context.coordinator.currentItemId = itemId
            context.coordinator.imageView?.image = image
            scrollView.setZoomScale(FileViewerGalleryBounds.minZoom, animated: false)
        } else if context.coordinator.imageView?.image !== image {
            context.coordinator.imageView?.image = image
        }
        let target = FileViewerGalleryBounds.clampZoom(zoomScale)
        if abs(scrollView.zoomScale - target) > 0.05 && !scrollView.isZooming {
            scrollView.setZoomScale(target, animated: true)
        }
    }

    final class Coordinator: NSObject, UIScrollViewDelegate {
        @Binding var zoomScale: CGFloat
        weak var scrollView: UIScrollView?
        weak var imageView: UIImageView?
        var currentItemId: String?

        init(zoomScale: Binding<CGFloat>) {
            _zoomScale = zoomScale
        }

        func viewForZooming(in scrollView: UIScrollView) -> UIView? {
            imageView
        }

        func scrollViewDidZoom(_ scrollView: UIScrollView) {
            let clamped = FileViewerGalleryBounds.clampZoom(scrollView.zoomScale)
            if abs(zoomScale - clamped) > 0.01 {
                zoomScale = clamped
            }
        }

        @objc func handleDoubleTap(_ gesture: UITapGestureRecognizer) {
            guard let scrollView else { return }
            let next = FileViewerGalleryBounds.toggleDoubleTapZoom(scrollView.zoomScale)
            if next <= FileViewerGalleryBounds.minZoom + 0.01 {
                scrollView.setZoomScale(next, animated: true)
            } else {
                let point = gesture.location(in: imageView)
                let size = CGSize(
                    width: scrollView.bounds.width / next,
                    height: scrollView.bounds.height / next
                )
                let origin = CGPoint(x: point.x - size.width / 2, y: point.y - size.height / 2)
                scrollView.zoom(to: CGRect(origin: origin, size: size), animated: true)
            }
        }
    }
}

private struct LightboxActivityShareSheet: UIViewControllerRepresentable {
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
