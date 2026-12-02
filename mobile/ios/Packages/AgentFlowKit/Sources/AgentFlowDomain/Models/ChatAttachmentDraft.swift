import Foundation

public struct ChatAttachmentDraft: Identifiable, Sendable, Equatable, Hashable {
    public static let maxAttachments = 4
    public static let maxSingleBytes = 8 * 1024 * 1024
    public static let maxTotalBytes = 12 * 1024 * 1024

    public let id: String
    public let name: String
    public let mimeType: String
    public let dataBase64: String
    public let sizeBytes: Int

    public var isImage: Bool {
        mimeType.lowercased().hasPrefix("image/")
    }

    public init(
        id: String = UUID().uuidString,
        name: String,
        mimeType: String,
        dataBase64: String,
        sizeBytes: Int
    ) {
        self.id = id
        self.name = name
        self.mimeType = mimeType
        self.dataBase64 = dataBase64
        self.sizeBytes = sizeBytes
    }
}
