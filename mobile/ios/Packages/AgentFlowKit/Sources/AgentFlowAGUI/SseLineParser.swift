import Foundation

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
    private var eventName: String?
    private var eventId: String?
    private var dataLines: [String] = []
    private var retryMs: Int?

    public init() {}

    public mutating func feed(line rawLine: String) -> SseFrame? {
        let line = rawLine.hasSuffix("\r") ? String(rawLine.dropLast()) : rawLine

        if line.isEmpty {
            return flush()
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

    public mutating func finish() -> SseFrame? {
        flush()
    }

    private mutating func flush() -> SseFrame? {
        defer {
            eventName = nil
            dataLines.removeAll(keepingCapacity: true)
            retryMs = nil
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
        let data = Data(frame.data.utf8)
        return try JSONDecoder().decode(AgUiEvent.self, from: data)
    }
}
