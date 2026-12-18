import Foundation

public enum SseParserError: Error, Sendable, Equatable, LocalizedError {
    case frameSizeExceeded(maxBytes: Int)

    public var errorDescription: String? {
        switch self {
        case .frameSizeExceeded(let maxBytes):
            return "SSE frame exceeded maximum allowed size of \(maxBytes) bytes."
        }
    }
}

public struct SseFrame: Sendable, Equatable {
    public let event: String?
    public let id: String?
    public let data: String
    public let retryMs: Int?

    public init(event: String? = nil, id: String? = nil, data: String, retryMs: Int? = nil) {
        self.event = event
        self.id = id
        self.data = data
        self.retryMs = retryMs
    }
}

public struct SseLineParser: Sendable {
    public static let defaultMaxFrameBytes: Int = 4 * 1024 * 1024

    public let maxFrameBytes: Int
    private var eventName: String?
    private var eventId: String?
    private var dataLines: [String] = []
    private var retryMs: Int?
    private var lineBuffer: [UInt8] = []
    private var accumulatedDataBytes: Int = 0

    public init(maxFrameBytes: Int = SseLineParser.defaultMaxFrameBytes) {
        self.maxFrameBytes = max(1, maxFrameBytes)
    }

    public mutating func feed(byte: UInt8) throws -> SseFrame? {
        if byte == 0x0A {
            if lineBuffer.last == 0x0D {
                lineBuffer.removeLast()
            }
            let line = String(decoding: lineBuffer, as: UTF8.self)
            lineBuffer.removeAll(keepingCapacity: true)
            return try feed(line: line)
        }

        if lineBuffer.count >= maxFrameBytes {
            resetAllBuffers()
            throw SseParserError.frameSizeExceeded(maxBytes: maxFrameBytes)
        }

        lineBuffer.append(byte)
        return nil
    }

    public mutating func feed<S: Sequence>(bytes: S) throws -> [SseFrame] where S.Element == UInt8 {
        var frames: [SseFrame] = []
        for byte in bytes {
            if let frame = try feed(byte: byte) {
                frames.append(frame)
            }
        }
        return frames
    }

    public mutating func feed(line rawLine: String) throws -> SseFrame? {
        let line = rawLine.hasSuffix("\r") ? String(rawLine.dropLast()) : rawLine

        if line.isEmpty {
            return flush()
        }

        if line.utf8.count > maxFrameBytes {
            resetFrameState()
            throw SseParserError.frameSizeExceeded(maxBytes: maxFrameBytes)
        }

        if line.hasPrefix(":") {
            return nil
        }

        let field: String
        let value: String
        if let colonIndex = line.firstIndex(of: ":") {
            field = String(line[..<colonIndex])
            let afterColon = line.index(after: colonIndex)
            if afterColon < line.endIndex && line[afterColon] == " " {
                value = String(line[line.index(after: afterColon)...])
            } else {
                value = String(line[afterColon...])
            }
        } else {
            field = line
            value = ""
        }

        switch field {
        case "event":
            eventName = value
        case "id":
            if !value.contains("\0") {
                eventId = value
            }
        case "data":
            let separatorBytes = dataLines.isEmpty ? 0 : 1
            let nextTotal = accumulatedDataBytes + separatorBytes + value.utf8.count
            if nextTotal > maxFrameBytes {
                resetFrameState()
                throw SseParserError.frameSizeExceeded(maxBytes: maxFrameBytes)
            }
            accumulatedDataBytes = nextTotal
            dataLines.append(value)
        case "retry":
            if let parsed = Int(value), parsed >= 0 {
                retryMs = parsed
            }
        default:
            break
        }

        return nil
    }

    public mutating func finish() throws -> SseFrame? {
        if !lineBuffer.isEmpty {
            if lineBuffer.last == 0x0D {
                lineBuffer.removeLast()
            }
            let trailingLine = String(decoding: lineBuffer, as: UTF8.self)
            lineBuffer.removeAll(keepingCapacity: true)
            if let flushed = try feed(line: trailingLine) {
                return flushed
            }
        }
        return flush()
    }

    private mutating func resetAllBuffers() {
        lineBuffer.removeAll(keepingCapacity: false)
        resetFrameState()
    }

    private mutating func resetFrameState() {
        eventName = nil
        dataLines.removeAll(keepingCapacity: true)
        retryMs = nil
        accumulatedDataBytes = 0
    }

    private mutating func flush() -> SseFrame? {
        defer {
            resetFrameState()
        }

        guard !dataLines.isEmpty else { return nil }
        return SseFrame(
            event: eventName,
            id: eventId,
            data: dataLines.joined(separator: "\n"),
            retryMs: retryMs
        )
    }

    public static func decodeAgUiEvent(from frame: SseFrame) throws -> AgUiEvent {
        switch A2UiLosslessJson.genUiEnvelope(in: frame.data) {
        case .dispatch(let event): return .genUiActivity(event)
        case .untrusted: throw GenUiEnvelopeError.untrustedIdentity
        case .ordinary: return try decodeOrdinaryEvent(from: frame)
        }
    }

    private static func decodeOrdinaryEvent(from frame: SseFrame) throws -> AgUiEvent {
        let event = try JSONDecoder().decode(AgUiEvent.self, from: Data(frame.data.utf8))
        switch event {
        case .activitySnapshot(_, let activityType, _, _, _) where GenUiActivityMapper.isGenUi(activityType),
             .activityDelta(_, let activityType, _, _) where GenUiActivityMapper.isGenUi(activityType):
            throw GenUiEnvelopeError.unverifiedEnvelope
        default:
            return event
        }
    }
}
