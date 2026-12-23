import Foundation

public struct SessionWorkRow: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let title: String
    public let status: String
    public let summary: String
    public let detail: String
    public let isFailed: Bool
    public let isNote: Bool

    public init(
        id: String,
        title: String,
        status: String = "",
        summary: String = "",
        detail: String = "",
        isFailed: Bool = false,
        isNote: Bool = false
    ) {
        self.id = id
        self.title = title
        self.status = status
        self.summary = summary
        self.detail = detail
        self.isFailed = isFailed
        self.isNote = isNote
    }

    public static func headline(_ rows: [SessionWorkRow]) -> String {
        let count = rows.filter { !$0.isNote }.count
        let failed = rows.filter(\.isFailed).count
        if count == 0 && rows.contains(where: \.isNote) { return "파일 기록이 일부 빠졌습니다" }
        return failed > 0 ? "작업 \(count)건 · 실패 \(failed)건" : "작업 \(count)건"
    }
}
