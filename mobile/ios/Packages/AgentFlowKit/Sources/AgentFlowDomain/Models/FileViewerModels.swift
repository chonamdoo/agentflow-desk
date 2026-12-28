import CoreGraphics
import Foundation

public enum ViewerKind: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case image
    case svg
    case markdown
    case html
    case code
    case json
    case csv
    case pdf
    case audio
    case video
    case binary
    case executable

    public var isMedia: Bool {
        self == .image || self == .svg || self == .video || self == .audio
    }

    public var isLightboxEligible: Bool {
        self == .image
    }

    public var supportsSourceToggle: Bool {
        self == .html || self == .markdown || self == .json || self == .csv || self == .svg
    }

    public var labelKo: String {
        switch self {
        case .image: return "이미지"
        case .svg: return "벡터 이미지"
        case .markdown: return "마크다운"
        case .html: return "HTML 문서"
        case .code: return "코드·텍스트"
        case .json: return "JSON"
        case .csv: return "CSV"
        case .pdf: return "PDF"
        case .audio: return "오디오"
        case .video: return "비디오"
        case .binary: return "바이너리"
        case .executable: return "실행 파일"
        }
    }

    public static func infer(fromFilename filename: String) -> ViewerKind {
        let lower = filename.lowercased()
        let ext = (lower as NSString).pathExtension
        switch ext {
        case "png", "jpg", "jpeg", "webp", "gif", "heic", "heif", "bmp", "tif", "tiff":
            return .image
        case "svg":
            return .svg
        case "md", "markdown", "mdx":
            return .markdown
        case "html", "htm":
            return .html
        case "json":
            return .json
        case "csv":
            return .csv
        case "pdf":
            return .pdf
        case "mp3", "m4a", "aac", "wav", "ogg", "flac":
            return .audio
        case "mp4", "mov", "m4v", "webm":
            return .video
        case "command", "sh", "bat", "cmd", "exe", "dmg", "pkg", "app", "dylib", "so":
            return .executable
        case "bin", "dat", "zip", "tar", "gz", "docx", "xlsx", "pptx":
            return .binary
        default:
            return .code
        }
    }
}

public enum FileViewerEligibility {
    public static func isLightboxImageAllowed(
        viewerKind: ViewerKind,
        mimeType: String,
        isExecutable: Bool,
        previewable: Bool,
        sizeBytes: UInt64,
        maxPreviewBytes: UInt64
    ) -> FileViewerError? {
        if isExecutable || viewerKind == .executable {
            return FileViewerError(
                kind: .unsupported,
                code: "executable_blocked",
                message: "실행 파일은 라이트박스에서 열 수 없어요"
            )
        }
        let lowerMime = mimeType.lowercased()
        if viewerKind == .svg || lowerMime.contains("svg") {
            return FileViewerError(
                kind: .unsupported,
                code: "svg_blocked",
                message: "SVG 파일은 라이트박스에서 열 수 없어요"
            )
        }
        if viewerKind != .image {
            return FileViewerError(
                kind: .unsupported,
                code: "not_image",
                message: "이미지만 라이트박스에서 열 수 있어요"
            )
        }
        if !previewable {
            return FileViewerError(
                kind: .unsupported,
                code: "not_previewable",
                message: "미리 볼 수 없는 이미지예요"
            )
        }
        if maxPreviewBytes > 0 && sizeBytes > maxPreviewBytes {
            return FileViewerError(
                kind: .tooLarge,
                code: "too_large",
                message: "미리보기 크기를 넘었어요"
            )
        }
        return nil
    }
}

public struct FileMetaResponse: Codable, Sendable, Equatable, Hashable {
    public let exists: Bool
    public let path: String
    public let name: String
    public let sizeBytes: UInt64
    public let etag: String
    public let viewerKind: ViewerKind
    public let mimeType: String
    public let isExecutable: Bool
    public let previewable: Bool
    public let maxPreviewBytes: UInt64

    public init(
        exists: Bool,
        path: String,
        name: String,
        sizeBytes: UInt64,
        etag: String,
        viewerKind: ViewerKind,
        mimeType: String,
        isExecutable: Bool,
        previewable: Bool,
        maxPreviewBytes: UInt64
    ) {
        self.exists = exists
        self.path = path
        self.name = name
        self.sizeBytes = sizeBytes
        self.etag = etag
        self.viewerKind = viewerKind
        self.mimeType = mimeType
        self.isExecutable = isExecutable
        self.previewable = previewable
        self.maxPreviewBytes = maxPreviewBytes
    }

    public var isLightboxEligible: Bool {
        FileViewerEligibility.isLightboxImageAllowed(
            viewerKind: viewerKind,
            mimeType: mimeType,
            isExecutable: isExecutable,
            previewable: previewable,
            sizeBytes: sizeBytes,
            maxPreviewBytes: maxPreviewBytes
        ) == nil
    }
}

public struct GalleryItem: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let index: Int
    public let path: String
    public let name: String
    public let sizeBytes: UInt64
    public let etag: String
    public let viewerKind: ViewerKind
    public let mimeType: String
    public let isExecutable: Bool
    public let previewable: Bool
    public let maxPreviewBytes: UInt64

    public var id: String { path }

    public init(
        index: Int,
        path: String,
        name: String,
        sizeBytes: UInt64,
        etag: String,
        viewerKind: ViewerKind,
        mimeType: String,
        isExecutable: Bool,
        previewable: Bool,
        maxPreviewBytes: UInt64
    ) {
        self.index = index
        self.path = path
        self.name = name
        self.sizeBytes = sizeBytes
        self.etag = etag
        self.viewerKind = viewerKind
        self.mimeType = mimeType
        self.isExecutable = isExecutable
        self.previewable = previewable
        self.maxPreviewBytes = maxPreviewBytes
    }

    public var isLightboxEligible: Bool {
        FileViewerEligibility.isLightboxImageAllowed(
            viewerKind: viewerKind,
            mimeType: mimeType,
            isExecutable: isExecutable,
            previewable: previewable,
            sizeBytes: sizeBytes,
            maxPreviewBytes: maxPreviewBytes
        ) == nil
    }
}

public struct GalleryResponse: Codable, Sendable, Equatable, Hashable {
    public let dir: String
    public let items: [GalleryItem]
    public let truncated: Bool

    public init(dir: String, items: [GalleryItem], truncated: Bool) {
        self.dir = dir
        self.items = items
        self.truncated = truncated
    }
}

public struct FileViewerPreviewPayload: Sendable, Equatable {
    public let body: String
    public let etag: String?
    public let contentType: String?

    public init(body: String, etag: String?, contentType: String?) {
        self.body = body
        self.etag = etag
        self.contentType = contentType
    }
}

public struct FileViewerRawPayload: Sendable, Equatable {
    public let data: Data
    public let etag: String?
    public let contentType: String?
    public let contentLength: UInt64?

    public init(
        data: Data,
        etag: String?,
        contentType: String?,
        contentLength: UInt64? = nil
    ) {
        self.data = data
        self.etag = etag
        self.contentType = contentType
        self.contentLength = contentLength
    }
}

public enum FileViewerErrorKind: Sendable, Equatable {
    case forbidden
    case changed
    case notFound
    case tooLarge
    case unsupported
    case invalidRequest
    case network(String)
}

public struct FileViewerError: Error, Sendable, Equatable {
    public let kind: FileViewerErrorKind
    public let code: String?
    public let message: String

    public init(kind: FileViewerErrorKind, code: String? = nil, message: String) {
        self.kind = kind
        self.code = code
        self.message = message
    }

    public static func fromHTTPStatus(_ status: Int, code: String?, message: String?) -> FileViewerError {
        let fallback = message?.trimmingCharacters(in: .whitespacesAndNewlines)
        switch status {
        case 401, 403:
            return FileViewerError(
                kind: .forbidden,
                code: code,
                message: (fallback?.isEmpty == false ? fallback : nil) ?? "이 파일을 볼 권한이 없어요"
            )
        case 404:
            return FileViewerError(
                kind: .notFound,
                code: code,
                message: (fallback?.isEmpty == false ? fallback : nil) ?? "파일을 찾을 수 없어요"
            )
        case 409, 412:
            return FileViewerError(
                kind: .changed,
                code: code,
                message: (fallback?.isEmpty == false ? fallback : nil) ?? "파일이 바뀌었어요. 다시 열어 주세요"
            )
        case 413:
            return FileViewerError(
                kind: .tooLarge,
                code: code,
                message: (fallback?.isEmpty == false ? fallback : nil) ?? "미리보기 크기를 넘었어요"
            )
        case 415:
            return FileViewerError(
                kind: .unsupported,
                code: code,
                message: (fallback?.isEmpty == false ? fallback : nil) ?? "이 형식은 미리 볼 수 없어요"
            )
        case 400:
            return FileViewerError(
                kind: .invalidRequest,
                code: code,
                message: (fallback?.isEmpty == false ? fallback : nil) ?? "파일 요청이 올바르지 않아요"
            )
        default:
            let detail = (fallback?.isEmpty == false ? fallback : nil) ?? "HTTP \(status)"
            return FileViewerError(kind: .network(detail), code: code, message: detail)
        }
    }
}

public struct FileViewerRequestToken: Sendable, Equatable, Hashable {
    public let viewerId: UUID
    public let generation: UInt64
    public let path: String
    public let etag: String?

    public init(viewerId: UUID, generation: UInt64, path: String, etag: String? = nil) {
        self.viewerId = viewerId
        self.generation = generation
        self.path = path
        self.etag = etag
    }

    public func matches(
        viewerId: UUID,
        generation: UInt64,
        path: String,
        expectedEtag: String? = nil
    ) -> Bool {
        guard self.viewerId == viewerId,
              self.generation == generation,
              self.path == path else {
            return false
        }
        if let expectedEtag, let actual = self.etag {
            return expectedEtag == actual
        }
        return true
    }
}

public enum FileViewerLayoutMode: String, CaseIterable, Sendable, Equatable {
    case list
    case grid
}

public enum FileViewerContentMode: String, CaseIterable, Sendable, Equatable {
    case preview
    case source
}

public protocol FileViewerDataSource: Sendable {
    func fetchMeta(projectId: String, path: String) async throws -> FileMetaResponse
    func fetchPreview(projectId: String, path: String) async throws -> FileViewerPreviewPayload
    func fetchRaw(
        projectId: String,
        path: String,
        expectedEtag: String?,
        byteRange: String?
    ) async throws -> FileViewerRawPayload
    func headRaw(projectId: String, path: String) async throws -> FileViewerRawPayload
    func fetchGallery(projectId: String, dir: String) async throws -> GalleryResponse
}

public extension FileViewerDataSource {
    func headRaw(projectId: String, path: String) async throws -> FileViewerRawPayload {
        let meta = try await fetchMeta(projectId: projectId, path: path)
        return FileViewerRawPayload(
            data: Data(),
            etag: meta.etag,
            contentType: meta.mimeType,
            contentLength: meta.sizeBytes
        )
    }
}

public enum FileViewerTextPolicy {
    public static func middleTruncateFilename(_ name: String, maxCharacters: Int = 28) -> String {
        guard maxCharacters >= 5, name.count > maxCharacters else {
            return name
        }
        let chars = Array(name)
        let ext: String
        let stemChars: [Character]
        if let dotIndex = chars.lastIndex(of: "."), dotIndex > 0, dotIndex < chars.count - 1 {
            ext = String(chars[dotIndex...])
            stemChars = Array(chars[..<dotIndex])
        } else {
            ext = ""
            stemChars = chars
        }
        let ellipsis = "…"
        let budget = maxCharacters - ellipsis.count - ext.count
        if budget >= 2 && !stemChars.isEmpty {
            let headCount = max(1, (budget + 1) / 2)
            let tailCount = max(0, budget - headCount)
            let head = String(stemChars.prefix(headCount))
            let tail = tailCount > 0 ? String(stemChars.suffix(tailCount)) : ""
            return head + ellipsis + tail + ext
        }
        let fallbackBudget = maxCharacters - ellipsis.count
        let headCount = max(1, fallbackBudget / 2)
        let tailCount = max(1, fallbackBudget - headCount)
        return String(chars.prefix(headCount)) + ellipsis + String(chars.suffix(tailCount))
    }

    public static func sanitizeTempFilename(_ rawName: String) -> String {
        let base = rawName.split(whereSeparator: { $0 == "/" || $0 == "\\" }).last.map(String.init) ?? "file"
        let filteredScalars = base.unicodeScalars.filter { scalar in
            let v = scalar.value
            if v < 0x20 || v == 0x7F { return false }
            if (0x202A...0x202E).contains(v) || (0x2066...0x2069).contains(v) { return false }
            return scalar != ":"
        }
        let cleaned = String(String.UnicodeScalarView(filteredScalars))
            .trimmingCharacters(in: .whitespacesAndNewlines)
        if cleaned.isEmpty || cleaned == "." || cleaned == ".." {
            return "file"
        }
        if cleaned.count > 120 {
            return middleTruncateFilename(cleaned, maxCharacters: 120).replacingOccurrences(of: "…", with: "_")
        }
        return cleaned
    }

    public static func formatByteSize(_ bytes: UInt64) -> String {
        let units = ["B", "KB", "MB", "GB"]
        var value = Double(bytes)
        var unitIndex = 0
        while value >= 1024 && unitIndex < units.count - 1 {
            value /= 1024
            unitIndex += 1
        }
        if unitIndex == 0 {
            return "\(bytes) B"
        }
        return String(format: "%.1f %@", value, units[unitIndex])
    }

    public static func normalizedEtag(_ raw: String?) -> String? {
        guard let raw else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    public static func etagsMatch(_ lhs: String?, _ rhs: String?) -> Bool {
        guard let a = normalizedEtag(lhs), let b = normalizedEtag(rhs) else {
            return false
        }
        if a.hasPrefix("W/") || b.hasPrefix("W/") {
            return false
        }
        return a == b
    }
}

public enum FileViewerGalleryBounds {
    public static let minZoom: CGFloat = 1.0
    public static let maxZoom: CGFloat = 8.0
    public static let doubleTapZoom: CGFloat = 2.0
    public static let zoomStepFactor: CGFloat = 1.25
    public static let swipeWidthThresholdFraction: CGFloat = 0.20
    public static let swipeDirectionalRatio: CGFloat = 1.5

    public static func clampIndex(_ index: Int, count: Int) -> Int {
        guard count > 0 else { return 0 }
        return max(0, min(index, count - 1))
    }

    public static func stepIndex(_ current: Int, delta: Int, count: Int) -> Int {
        guard count > 0 else { return 0 }
        return clampIndex(current + delta, count: count)
    }

    public static func clampZoom(_ scale: CGFloat) -> CGFloat {
        guard scale.isFinite else { return minZoom }
        return max(minZoom, min(scale, maxZoom))
    }

    public static func toggleDoubleTapZoom(_ current: CGFloat) -> CGFloat {
        current <= minZoom + 0.05 ? doubleTapZoom : minZoom
    }

    public static func canSwipeSlide(
        zoomScale: CGFloat,
        horizontalDrag: CGFloat,
        verticalDrag: CGFloat,
        viewportWidth: CGFloat
    ) -> Bool {
        guard zoomScale <= minZoom + 0.01, viewportWidth > 0 else {
            return false
        }
        let absH = abs(horizontalDrag)
        let absV = abs(verticalDrag)
        return absH >= viewportWidth * swipeWidthThresholdFraction
            && absH >= max(absV, 0.001) * swipeDirectionalRatio
    }

    public static func indicatorText(
        filename: String,
        index: Int,
        count: Int,
        maxCharacters: Int = 24
    ) -> String {
        let truncated = FileViewerTextPolicy.middleTruncateFilename(filename, maxCharacters: maxCharacters)
        guard count > 0 else { return truncated }
        let safeIndex = clampIndex(index, count: count) + 1
        return "\(truncated) (\(safeIndex)/\(count))"
    }
}

public enum FileViewerCsvResult: Sendable, Equatable {
    case table(headers: [String], rows: [[String]])
    case exceededLimit(reason: String)
}

public enum FileViewerCsvParser {
    public static let maxRows = 10_000
    public static let maxColumns = 200
    public static let maxTotalCells = 100_000

    public static func parse(
        _ input: String,
        maxRows: Int = FileViewerCsvParser.maxRows,
        maxColumns: Int = FileViewerCsvParser.maxColumns,
        maxTotalCells: Int = FileViewerCsvParser.maxTotalCells
    ) -> FileViewerCsvResult {
        var text = input
        if text.hasPrefix("\u{FEFF}") {
            text.removeFirst()
        }
        if text.isEmpty {
            return .table(headers: [], rows: [])
        }
        var rows: [[String]] = []
        var currentRow: [String] = []
        var currentField = ""
        var fieldStarted = false
        var inQuotes = false
        var totalCells = 0
        let scalars = Array(text.unicodeScalars)
        var i = 0

        func commitCell() -> String? {
            currentRow.append(currentField)
            currentField = ""
            fieldStarted = false
            totalCells += 1
            if currentRow.count > maxColumns {
                return "열 개수 한도(\(maxColumns))를 넘어 소스로 표시합니다"
            }
            if totalCells > maxTotalCells {
                return "셀 개수 한도(\(maxTotalCells))를 넘어 소스로 표시합니다"
            }
            return nil
        }

        func commitRow() -> String? {
            rows.append(currentRow)
            currentRow = []
            if rows.count > maxRows {
                return "행 개수 한도(\(maxRows))를 넘어 소스로 표시합니다"
            }
            return nil
        }

        while i < scalars.count {
            let s = scalars[i]
            if inQuotes {
                if s == "\"" {
                    if i + 1 < scalars.count && scalars[i + 1] == "\"" {
                        currentField.append("\"")
                        fieldStarted = true
                        i += 2
                        continue
                    }
                    inQuotes = false
                    i += 1
                    continue
                }
                if s == "\r" && i + 1 < scalars.count && scalars[i + 1] == "\n" {
                    currentField.append("\n")
                    fieldStarted = true
                    i += 2
                    continue
                }
                currentField.unicodeScalars.append(s)
                fieldStarted = true
                i += 1
            } else {
                if s == "\"" && currentField.isEmpty {
                    inQuotes = true
                    fieldStarted = true
                    i += 1
                } else if s == "," {
                    if let reason = commitCell() {
                        return .exceededLimit(reason: reason)
                    }
                    i += 1
                } else if s == "\r" {
                    if let reason = commitCell() {
                        return .exceededLimit(reason: reason)
                    }
                    if let reason = commitRow() {
                        return .exceededLimit(reason: reason)
                    }
                    if i + 1 < scalars.count && scalars[i + 1] == "\n" {
                        i += 2
                    } else {
                        i += 1
                    }
                } else if s == "\n" {
                    if let reason = commitCell() {
                        return .exceededLimit(reason: reason)
                    }
                    if let reason = commitRow() {
                        return .exceededLimit(reason: reason)
                    }
                    i += 1
                } else {
                    currentField.unicodeScalars.append(s)
                    fieldStarted = true
                    i += 1
                }
            }
        }

        if fieldStarted || !currentField.isEmpty || !currentRow.isEmpty {
            if let reason = commitCell() {
                return .exceededLimit(reason: reason)
            }
            if let reason = commitRow() {
                return .exceededLimit(reason: reason)
            }
        }

        guard let header = rows.first else {
            return .table(headers: [], rows: [])
        }
        let dataRows = Array(rows.dropFirst())
        return .table(headers: header, rows: dataRows)
    }
}

public indirect enum FileViewerJsonNode: Sendable, Equatable {
    public struct Entry: Sendable, Equatable {
        public let key: String
        public let value: FileViewerJsonNode

        public init(key: String, value: FileViewerJsonNode) {
            self.key = key
            self.value = value
        }
    }

    case object([Entry])
    case array([FileViewerJsonNode])
    case string(String)
    case number(String)
    case bool(Bool)
    case null

    public var summaryText: String {
        switch self {
        case .object(let entries): return "{\(entries.count)}"
        case .array(let items): return "[\(items.count)]"
        case .string(let s): return "\"\(s)\""
        case .number(let n): return n
        case .bool(let b): return b ? "true" : "false"
        case .null: return "null"
        }
    }
}

public struct FileViewerJsonTable: Sendable, Equatable {
    public let columns: [String]
    public let rows: [[String]]

    public init(columns: [String], rows: [[String]]) {
        self.columns = columns
        self.rows = rows
    }
}

public enum FileViewerJsonResult: Sendable, Equatable {
    case parsed(root: FileViewerJsonNode, table: FileViewerJsonTable?)
    case exceededLimit(reason: String)
    case invalid(reason: String)
}

public enum FileViewerJsonParser {
    public static let maxDepth = 64
    public static let maxNodes = 100_000
    public static let maxTableRows = 10_000
    public static let maxTableColumns = 200

    private final class State {
        let bytes: [UInt8]
        var index: Int = 0
        var nodeCount: Int = 0
        let maxDepth: Int
        let maxNodes: Int

        init(text: String, maxDepth: Int, maxNodes: Int) {
            self.bytes = Array(text.utf8)
            self.maxDepth = maxDepth
            self.maxNodes = maxNodes
        }

        func skipWhitespace() {
            while index < bytes.count {
                switch bytes[index] {
                case 0x20, 0x09, 0x0A, 0x0D:
                    index += 1
                default:
                    return
                }
            }
        }

        func consumeNode() throws -> Void {
            nodeCount += 1
            if nodeCount > maxNodes {
                throw ParseFailure.limit("노드 개수 한도(\(maxNodes))를 넘어 소스로 표시합니다")
            }
        }

        func parseValue(depth: Int) throws -> FileViewerJsonNode {
            skipWhitespace()
            if depth > maxDepth {
                throw ParseFailure.limit("중첩 깊이 한도(\(maxDepth))를 넘어 소스로 표시합니다")
            }
            guard index < bytes.count else {
                throw ParseFailure.invalid("JSON 끝이 예상보다 빨랐어요")
            }
            try consumeNode()
            switch bytes[index] {
            case UInt8(ascii: "{"):
                return try parseObject(depth: depth + 1)
            case UInt8(ascii: "["):
                return try parseArray(depth: depth + 1)
            case UInt8(ascii: "\""):
                return .string(try parseString())
            case UInt8(ascii: "t"):
                try expectLiteral("true")
                return .bool(true)
            case UInt8(ascii: "f"):
                try expectLiteral("false")
                return .bool(false)
            case UInt8(ascii: "n"):
                try expectLiteral("null")
                return .null
            case UInt8(ascii: "-"), UInt8(ascii: "0")...UInt8(ascii: "9"):
                return .number(try parseNumberLiteral())
            default:
                throw ParseFailure.invalid("올바르지 않은 JSON 문자가 포함됐어요")
            }
        }

        func expectLiteral(_ literal: String) throws {
            let expected = Array(literal.utf8)
            guard index + expected.count <= bytes.count else {
                throw ParseFailure.invalid("올바르지 않은 JSON 리터럴이에요")
            }
            for offset in 0..<expected.count where bytes[index + offset] != expected[offset] {
                throw ParseFailure.invalid("올바르지 않은 JSON 리터럴이에요")
            }
            index += expected.count
        }

        func parseObject(depth: Int) throws -> FileViewerJsonNode {
            if depth > maxDepth {
                throw ParseFailure.limit("중첩 깊이 한도(\(maxDepth))를 넘어 소스로 표시합니다")
            }
            index += 1
            skipWhitespace()
            var entries: [FileViewerJsonNode.Entry] = []
            if index < bytes.count && bytes[index] == UInt8(ascii: "}") {
                index += 1
                return .object(entries)
            }
            while true {
                skipWhitespace()
                guard index < bytes.count && bytes[index] == UInt8(ascii: "\"") else {
                    throw ParseFailure.invalid("JSON 객체 키가 필요해요")
                }
                let key = try parseString()
                skipWhitespace()
                guard index < bytes.count && bytes[index] == UInt8(ascii: ":") else {
                    throw ParseFailure.invalid("JSON 객체 구분자 ':'가 필요해요")
                }
                index += 1
                let value = try parseValue(depth: depth)
                entries.append(FileViewerJsonNode.Entry(key: key, value: value))
                skipWhitespace()
                guard index < bytes.count else {
                    throw ParseFailure.invalid("닫히지 않은 JSON 객체예요")
                }
                if bytes[index] == UInt8(ascii: "}") {
                    index += 1
                    return .object(entries)
                }
                guard bytes[index] == UInt8(ascii: ",") else {
                    throw ParseFailure.invalid("JSON 객체 쉼표 ','가 필요해요")
                }
                index += 1
            }
        }

        func parseArray(depth: Int) throws -> FileViewerJsonNode {
            if depth > maxDepth {
                throw ParseFailure.limit("중첩 깊이 한도(\(maxDepth))를 넘어 소스로 표시합니다")
            }
            index += 1
            skipWhitespace()
            var items: [FileViewerJsonNode] = []
            if index < bytes.count && bytes[index] == UInt8(ascii: "]") {
                index += 1
                return .array(items)
            }
            while true {
                let value = try parseValue(depth: depth)
                items.append(value)
                skipWhitespace()
                guard index < bytes.count else {
                    throw ParseFailure.invalid("닫히지 않은 JSON 배열이에요")
                }
                if bytes[index] == UInt8(ascii: "]") {
                    index += 1
                    return .array(items)
                }
                guard bytes[index] == UInt8(ascii: ",") else {
                    throw ParseFailure.invalid("JSON 배열 쉼표 ','가 필요해요")
                }
                index += 1
            }
        }

        func parseString() throws -> String {
            index += 1
            var out: [UInt8] = []
            while index < bytes.count {
                let b = bytes[index]
                if b == UInt8(ascii: "\"") {
                    index += 1
                    guard let s = String(bytes: out, encoding: .utf8) else {
                        throw ParseFailure.invalid("유효하지 않은 UTF-8 문자열이에요")
                    }
                    return s
                }
                if b < 0x20 {
                    throw ParseFailure.invalid("JSON 문자열에 제어 문자가 있어요")
                }
                if b == UInt8(ascii: "\\") {
                    index += 1
                    guard index < bytes.count else {
                        throw ParseFailure.invalid("불완전한 이스케이프 시퀀스예요")
                    }
                    let esc = bytes[index]
                    index += 1
                    switch esc {
                    case UInt8(ascii: "\""), UInt8(ascii: "\\"), UInt8(ascii: "/"):
                        out.append(esc)
                    case UInt8(ascii: "b"): out.append(0x08)
                    case UInt8(ascii: "f"): out.append(0x0C)
                    case UInt8(ascii: "n"): out.append(0x0A)
                    case UInt8(ascii: "r"): out.append(0x0D)
                    case UInt8(ascii: "t"): out.append(0x09)
                    case UInt8(ascii: "u"):
                        let unit = try parseHex4()
                        if (0xD800...0xDBFF).contains(unit) {
                            guard index + 2 <= bytes.count,
                                  bytes[index] == UInt8(ascii: "\\"),
                                  bytes[index + 1] == UInt8(ascii: "u") else {
                                throw ParseFailure.invalid("불완전한 서로게이트 페어예요")
                            }
                            index += 2
                            let low = try parseHex4()
                            guard (0xDC00...0xDFFF).contains(low) else {
                                throw ParseFailure.invalid("잘못된 서로게이트 페어예요")
                            }
                            let combined = 0x10000 + ((UInt32(unit - 0xD800) << 10) | UInt32(low - 0xDC00))
                            guard let scalar = UnicodeScalar(combined) else {
                                throw ParseFailure.invalid("잘못된 유니코드 값이에요")
                            }
                            out.append(contentsOf: String(scalar).utf8)
                        } else if let scalar = UnicodeScalar(unit) {
                            out.append(contentsOf: String(scalar).utf8)
                        } else {
                            throw ParseFailure.invalid("잘못된 유니코드 이스케이프예요")
                        }
                    default:
                        throw ParseFailure.invalid("알 수 없는 이스케이프 문자예요")
                    }
                } else {
                    out.append(b)
                    index += 1
                }
            }
            throw ParseFailure.invalid("닫히지 않은 JSON 문자열이에요")
        }

        func parseHex4() throws -> UInt16 {
            guard index + 4 <= bytes.count else {
                throw ParseFailure.invalid("불완전한 유니코드 이스케이프예요")
            }
            var value: UInt16 = 0
            for _ in 0..<4 {
                let b = bytes[index]
                index += 1
                let digit: UInt16
                switch b {
                case UInt8(ascii: "0")...UInt8(ascii: "9"): digit = UInt16(b - UInt8(ascii: "0"))
                case UInt8(ascii: "a")...UInt8(ascii: "f"): digit = UInt16(b - UInt8(ascii: "a")) + 10
                case UInt8(ascii: "A")...UInt8(ascii: "F"): digit = UInt16(b - UInt8(ascii: "A")) + 10
                default: throw ParseFailure.invalid("잘못된 16진수 숫자예요")
                }
                value = (value << 4) | digit
            }
            return value
        }

        func parseNumberLiteral() throws -> String {
            let start = index
            if bytes[index] == UInt8(ascii: "-") {
                index += 1
            }
            guard index < bytes.count else {
                throw ParseFailure.invalid("잘못된 JSON 숫자예요")
            }
            if bytes[index] == UInt8(ascii: "0") {
                index += 1
            } else if (UInt8(ascii: "1")...UInt8(ascii: "9")).contains(bytes[index]) {
                while index < bytes.count && (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(bytes[index]) {
                    index += 1
                }
            } else {
                throw ParseFailure.invalid("잘못된 JSON 숫자예요")
            }
            if index < bytes.count && bytes[index] == UInt8(ascii: ".") {
                index += 1
                guard index < bytes.count && (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(bytes[index]) else {
                    throw ParseFailure.invalid("잘못된 소수부예요")
                }
                while index < bytes.count && (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(bytes[index]) {
                    index += 1
                }
            }
            if index < bytes.count && (bytes[index] == UInt8(ascii: "e") || bytes[index] == UInt8(ascii: "E")) {
                index += 1
                if index < bytes.count && (bytes[index] == UInt8(ascii: "+") || bytes[index] == UInt8(ascii: "-")) {
                    index += 1
                }
                guard index < bytes.count && (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(bytes[index]) else {
                    throw ParseFailure.invalid("잘못된 지수부예요")
                }
                while index < bytes.count && (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(bytes[index]) {
                    index += 1
                }
            }
            return String(decoding: bytes[start..<index], as: UTF8.self)
        }
    }

    private enum ParseFailure: Error {
        case limit(String)
        case invalid(String)
    }

    public static func parse(
        _ input: String,
        maxDepth: Int = FileViewerJsonParser.maxDepth,
        maxNodes: Int = FileViewerJsonParser.maxNodes
    ) -> FileViewerJsonResult {
        var text = input
        if text.hasPrefix("\u{FEFF}") {
            text.removeFirst()
        }
        let state = State(text: text, maxDepth: maxDepth, maxNodes: maxNodes)
        do {
            let root = try state.parseValue(depth: 0)
            state.skipWhitespace()
            guard state.index == state.bytes.count else {
                return .invalid(reason: "JSON 본문 뒤에 예상하지 못한 문자가 있어요")
            }
            let table = projectTable(from: root)
            return .parsed(root: root, table: table)
        } catch ParseFailure.limit(let reason) {
            return .exceededLimit(reason: reason)
        } catch ParseFailure.invalid(let reason) {
            return .invalid(reason: reason)
        } catch {
            return .invalid(reason: "JSON을 해석하지 못했어요")
        }
    }

    private static func projectTable(from root: FileViewerJsonNode) -> FileViewerJsonTable? {
        guard case .array(let items) = root,
              !items.isEmpty,
              items.count <= maxTableRows else {
            return nil
        }
        var columns: [String] = []
        var columnSet: Set<String> = []
        var parsedRows: [[String: String]] = []
        parsedRows.reserveCapacity(items.count)

        for item in items {
            guard case .object(let entries) = item else {
                return nil
            }
            var map: [String: String] = [:]
            for entry in entries {
                if !columnSet.contains(entry.key) {
                    if columns.count >= maxTableColumns {
                        return nil
                    }
                    columnSet.insert(entry.key)
                    columns.append(entry.key)
                }
                if map[entry.key] == nil {
                    map[entry.key] = cellString(entry.value)
                }
            }
            parsedRows.append(map)
        }
        guard !columns.isEmpty else { return nil }
        let rows = parsedRows.map { row in columns.map { row[$0] ?? "" } }
        return FileViewerJsonTable(columns: columns, rows: rows)
    }

    private static func cellString(_ node: FileViewerJsonNode) -> String {
        switch node {
        case .string(let s): return s
        case .number(let n): return n
        case .bool(let b): return b ? "true" : "false"
        case .null: return ""
        case .object, .array: return node.summaryText
        }
    }
}

public enum FileViewerHtmlDocument {
    public static func wrapStaticDocument(_ sanitizedHtml: String) -> String {
        let nonce = UUID().uuidString.replacingOccurrences(of: "-", with: "")
        let csp = "default-src 'none'; img-src data:; style-src 'nonce-\(nonce)'; base-uri 'none'; form-action 'none'; connect-src 'none'; object-src 'none'; frame-src 'none'"
        let styleBlock = """
        :root { color-scheme: light dark; }
        html, body { margin: 0; padding: 12px 16px; font-family: -apple-system, BlinkMacSystemFont, sans-serif; font-size: 15px; line-height: 1.55; color: CanvasText; background: Canvas; word-break: break-word; }
        img { max-width: 100%; height: auto; }
        table { border-collapse: collapse; width: 100%; margin: 8px 0; }
        th, td { border: 1px solid GrayText; padding: 6px 8px; text-align: left; }
        pre, code { font-family: ui-monospace, SFMono-Regular, monospace; font-size: 13px; white-space: pre-wrap; }
        blockquote { margin: 8px 0; padding-left: 12px; border-left: 2px solid GrayText; }
        """
        return """
        <!doctype html>
        <html lang="ko">
        <head>
        <meta charset="utf-8">
        <meta name="viewport" content="width=device-width, initial-scale=1.0">
        <meta http-equiv="Content-Security-Policy" content="\(csp)">
        <style nonce="\(nonce)">\(styleBlock)</style>
        </head>
        <body>\(sanitizedHtml)</body>
        </html>
        """
    }
}

public final class FileViewerTempFileManager: @unchecked Sendable {
    public static let defaultRootDirectoryName = "af-file-viewer-preview"
    public static let defaultMaxExportAge: TimeInterval = 600

    private static let registryLock = NSLock()
    nonisolated(unsafe) private static var activeViewerCounts: [UUID: Int] = [:]

    private static func registerViewer(_ id: UUID) {
        registryLock.withLock {
            activeViewerCounts[id, default: 0] += 1
        }
    }

    private static func unregisterViewer(_ id: UUID) {
        registryLock.withLock {
            if let count = activeViewerCounts[id] {
                if count <= 1 {
                    activeViewerCounts.removeValue(forKey: id)
                } else {
                    activeViewerCounts[id] = count - 1
                }
            }
        }
    }

    private let lock = NSLock()
    private let rootDirectory: URL
    private let viewerId: UUID
    private let fileManager: FileManager
    private var activePreviewDir: URL?
    private var activePreviewFile: URL?
    private var activeExportDirs: Set<URL> = []
    private var cleanupEpoch: UInt64 = 0

    public init(
        viewerId: UUID = UUID(),
        baseDirectory: URL? = nil,
        fileManager: FileManager = .default,
        sweepStaleOnInit: Bool = true,
        maxExportAge: TimeInterval = FileViewerTempFileManager.defaultMaxExportAge
    ) {
        self.viewerId = viewerId
        self.fileManager = fileManager
        self.rootDirectory = baseDirectory
            ?? fileManager.temporaryDirectory.appendingPathComponent(Self.defaultRootDirectoryName, isDirectory: true)
        Self.registerViewer(viewerId)
        if sweepStaleOnInit {
            sweepStaleTempDirs(maxExportAge: maxExportAge)
        }
    }

    deinit {
        cleanupAll()
        Self.unregisterViewer(viewerId)
    }

    public var currentPreviewFileURL: URL? {
        lock.withLock { activePreviewFile }
    }

    public var previewRootDirectory: URL {
        rootDirectory
    }

    public func writePreviewFile(data: Data, filename: String) throws -> URL {
        cleanupPreview()
        let safeName = FileViewerTextPolicy.sanitizeTempFilename(filename)
        let dir = rootDirectory
            .appendingPathComponent("previews", isDirectory: true)
            .appendingPathComponent(viewerId.uuidString, isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        let fileURL = dir.appendingPathComponent(safeName, isDirectory: false)
        try writeIsolatedFile(data: data, in: dir, fileURL: fileURL)
        lock.withLock {
            activePreviewDir = dir
            activePreviewFile = fileURL
        }
        return fileURL
    }

    public func cleanupPreview() {
        let dirToRemove = lock.withLock { () -> URL? in
            let dir = activePreviewDir
            activePreviewDir = nil
            activePreviewFile = nil
            return dir
        }
        if let dirToRemove {
            try? fileManager.removeItem(at: dirToRemove)
        }
        let viewerDir = rootDirectory
            .appendingPathComponent("previews", isDirectory: true)
            .appendingPathComponent(viewerId.uuidString, isDirectory: true)
        if let contents = try? fileManager.contentsOfDirectory(atPath: viewerDir.path), contents.isEmpty {
            try? fileManager.removeItem(at: viewerDir)
        }
    }

    public func createExportCopy(data: Data, filename: String) throws -> URL {
        try createExportCopy(data: data, filename: filename, beforeWrite: nil)
    }

    func createExportCopy(
        data: Data,
        filename: String,
        beforeWrite: (() -> Void)?
    ) throws -> URL {
        let safeName = FileViewerTextPolicy.sanitizeTempFilename(filename)
        let dir = rootDirectory
            .appendingPathComponent("exports", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        let fileURL = dir.appendingPathComponent(safeName, isDirectory: false)
        let epoch = lock.withLock { () -> UInt64 in
            activeExportDirs.insert(dir)
            return cleanupEpoch
        }
        beforeWrite?()
        do {
            try writeIsolatedFile(data: data, in: dir, fileURL: fileURL)
        } catch {
            _ = lock.withLock {
                activeExportDirs.remove(dir)
            }
            try? fileManager.removeItem(at: dir)
            throw error
        }
        let invalidated = lock.withLock { () -> Bool in
            guard cleanupEpoch != epoch else { return false }
            activeExportDirs.remove(dir)
            return true
        }
        if invalidated {
            try? fileManager.removeItem(at: dir)
            throw CancellationError()
        }
        return fileURL
    }

    public func cleanupExportCopy(_ url: URL) {
        let dir = url.deletingLastPathComponent()
        let shouldRemove = lock.withLock { () -> Bool in
            if activeExportDirs.contains(dir) {
                activeExportDirs.remove(dir)
                return true
            }
            return dir.path.hasPrefix(rootDirectory.appendingPathComponent("exports", isDirectory: true).path)
        }
        if shouldRemove {
            try? fileManager.removeItem(at: dir)
        }
    }

    public func cleanupAll() {
        cleanupPreview()
        let exports = lock.withLock { () -> [URL] in
            cleanupEpoch &+= 1
            let all = Array(activeExportDirs)
            activeExportDirs.removeAll()
            return all
        }
        for dir in exports {
            try? fileManager.removeItem(at: dir)
        }
    }

    public func sweepStaleTempDirs(maxExportAge: TimeInterval = FileViewerTempFileManager.defaultMaxExportAge) {
        let previewsRoot = rootDirectory.appendingPathComponent("previews", isDirectory: true)
        if let viewerEntries = try? fileManager.contentsOfDirectory(
            at: previewsRoot,
            includingPropertiesForKeys: [.isDirectoryKey],
            options: []
        ) {
            for entry in viewerEntries {
                let name = entry.lastPathComponent
                if name == viewerId.uuidString {
                    continue
                }
                Self.registryLock.withLock {
                    if let entryUUID = UUID(uuidString: name), Self.activeViewerCounts[entryUUID] != nil {
                        return
                    }
                    if Self.activeViewerCounts.keys.contains(where: { $0.uuidString == name }) {
                        return
                    }
                    try? fileManager.removeItem(at: entry)
                }
            }
        }
        let exportsRoot = rootDirectory.appendingPathComponent("exports", isDirectory: true)
        let cutoff = Date().addingTimeInterval(-max(0, maxExportAge))
        if let exportEntries = try? fileManager.contentsOfDirectory(
            at: exportsRoot,
            includingPropertiesForKeys: [.contentModificationDateKey],
            options: []
        ) {
            for entry in exportEntries {
                let values = try? entry.resourceValues(forKeys: [.contentModificationDateKey])
                let modified = values?.contentModificationDate ?? .distantPast
                if modified <= cutoff {
                    try? fileManager.removeItem(at: entry)
                }
            }
        }
    }

    private func writeIsolatedFile(data: Data, in dir: URL, fileURL: URL) throws {
        var dirAttributes: [FileAttributeKey: Any] = [.posixPermissions: 0o700]
        #if os(iOS)
        dirAttributes[.protectionKey] = FileProtectionType.completeUnlessOpen
        #endif
        try fileManager.createDirectory(
            at: dir,
            withIntermediateDirectories: true,
            attributes: dirAttributes
        )
        var mutableDir = dir
        var dirResources = URLResourceValues()
        dirResources.isExcludedFromBackup = true
        try? mutableDir.setResourceValues(dirResources)

        var fileAttributes: [FileAttributeKey: Any] = [.posixPermissions: 0o600]
        #if os(iOS)
        fileAttributes[.protectionKey] = FileProtectionType.completeUnlessOpen
        #endif
        let created = fileManager.createFile(atPath: fileURL.path, contents: data, attributes: fileAttributes)
        if !created {
            try data.write(to: fileURL, options: [.atomic])
            try? fileManager.setAttributes(fileAttributes, ofItemAtPath: fileURL.path)
        }
        var mutableFile = fileURL
        var fileResources = URLResourceValues()
        fileResources.isExcludedFromBackup = true
        try? mutableFile.setResourceValues(fileResources)
    }
}
