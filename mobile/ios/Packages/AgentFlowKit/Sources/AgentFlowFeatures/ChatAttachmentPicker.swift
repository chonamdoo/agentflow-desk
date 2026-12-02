import AgentFlowDomain
import Foundation
import SwiftUI
import UniformTypeIdentifiers

#if os(iOS)
import PhotosUI
import UIKit
#endif

enum ChatAttachmentNormalizer {
    private static let reencodeThresholdBytes = 2 * 1024 * 1024
    private static let maxImageDimension: CGFloat = 2048

    static func append(
        _ draft: ChatAttachmentDraft,
        to current: [ChatAttachmentDraft]
    ) -> Result<[ChatAttachmentDraft], AttachmentValidationError> {
        guard current.count < ChatAttachmentDraft.maxAttachments else {
            return .failure(.tooMany)
        }
        guard draft.sizeBytes <= ChatAttachmentDraft.maxSingleBytes else {
            return .failure(.singleTooLarge)
        }
        let nextTotal = current.reduce(0) { $0 + $1.sizeBytes } + draft.sizeBytes
        guard nextTotal <= ChatAttachmentDraft.maxTotalBytes else {
            return .failure(.totalTooLarge)
        }
        return .success(current + [draft])
    }

    static func makeDraft(
        data: Data,
        fileName: String,
        mimeType: String
    ) -> Result<ChatAttachmentDraft, AttachmentValidationError> {
        guard !data.isEmpty else { return .failure(.empty) }
        let normalized = normalizePayload(data: data, fileName: fileName, mimeType: mimeType)
        guard normalized.data.count <= ChatAttachmentDraft.maxSingleBytes else {
            return .failure(.singleTooLarge)
        }
        return .success(
            ChatAttachmentDraft(
                name: normalized.name,
                mimeType: normalized.mimeType,
                dataBase64: normalized.data.base64EncodedString(),
                sizeBytes: normalized.data.count
            )
        )
    }

    static func inferMimeType(for url: URL) -> String {
        if let type = UTType(filenameExtension: url.pathExtension),
           let preferred = type.preferredMIMEType {
            return preferred
        }
        switch url.pathExtension.lowercased() {
        case "jpg", "jpeg": return "image/jpeg"
        case "png": return "image/png"
        case "webp": return "image/webp"
        case "gif": return "image/gif"
        case "pdf": return "application/pdf"
        case "md", "markdown": return "text/markdown"
        case "csv": return "text/csv"
        case "json": return "application/json"
        default: return "text/plain"
        }
    }

    private static func normalizePayload(
        data: Data,
        fileName: String,
        mimeType: String
    ) -> (data: Data, mimeType: String, name: String) {
        let lowerMime = mimeType
            .split(separator: ";")
            .first
            .map { String($0).trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
            ?? "application/octet-stream"
        guard lowerMime.hasPrefix("image/") else {
            return (data, lowerMime, fileName)
        }
        let directAllowed = lowerMime == "image/jpeg" || lowerMime == "image/png" || lowerMime == "image/webp" || lowerMime == "image/gif"
        if directAllowed && data.count <= reencodeThresholdBytes {
            return (data, lowerMime, fileName)
        }
        #if os(iOS)
        if let image = UIImage(data: data),
           let jpeg = encodeBoundedJPEG(image) {
            let base = (fileName as NSString).deletingPathExtension
            let nextName = (base.isEmpty ? "photo" : base) + ".jpg"
            return (jpeg, "image/jpeg", nextName)
        }
        #endif
        return (data, lowerMime, fileName)
    }

    #if os(iOS)
    static func encodeBoundedJPEG(_ image: UIImage) -> Data? {
        let maxSide = max(image.size.width, image.size.height)
        let targetImage: UIImage
        if maxSide > maxImageDimension, maxSide > 0 {
            let scale = maxImageDimension / maxSide
            let newSize = CGSize(width: floor(image.size.width * scale), height: floor(image.size.height * scale))
            let renderer = UIGraphicsImageRenderer(size: newSize)
            targetImage = renderer.image { _ in
                image.draw(in: CGRect(origin: .zero, size: newSize))
            }
        } else {
            targetImage = image
        }
        return targetImage.jpegData(compressionQuality: 0.85)
    }
    #endif
}

enum AttachmentValidationError: LocalizedError, Equatable {
    case empty
    case tooMany
    case singleTooLarge
    case totalTooLarge
    case unreadable

    var errorDescription: String? {
        switch self {
        case .empty:
            return "빈 파일은 첨부할 수 없습니다."
        case .tooMany:
            return "첨부 파일은 최대 \(ChatAttachmentDraft.maxAttachments)개까지 보낼 수 있습니다."
        case .singleTooLarge:
            return "첨부 파일은 1개당 최대 8MB까지 보낼 수 있습니다."
        case .totalTooLarge:
            return "전체 첨부 용량은 최대 12MB까지 보낼 수 있습니다."
        case .unreadable:
            return "선택한 파일을 읽지 못했습니다."
        }
    }
}

#if os(iOS)
struct CameraImagePickerSheet: UIViewControllerRepresentable {
    let onImageCaptured: (UIImage) -> Void
    let onCancel: () -> Void

    static var isCameraAvailable: Bool {
        UIImagePickerController.isSourceTypeAvailable(.camera)
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(onImageCaptured: onImageCaptured, onCancel: onCancel)
    }

    func makeUIViewController(context: Context) -> UIImagePickerController {
        let controller = UIImagePickerController()
        controller.sourceType = .camera
        controller.delegate = context.coordinator
        return controller
    }

    func updateUIViewController(_ uiViewController: UIImagePickerController, context: Context) {}

    final class Coordinator: NSObject, UINavigationControllerDelegate, UIImagePickerControllerDelegate {
        private let onImageCaptured: (UIImage) -> Void
        private let onCancel: () -> Void

        init(onImageCaptured: @escaping (UIImage) -> Void, onCancel: @escaping () -> Void) {
            self.onImageCaptured = onImageCaptured
            self.onCancel = onCancel
        }

        func imagePickerController(
            _ picker: UIImagePickerController,
            didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]
        ) {
            if let image = info[.originalImage] as? UIImage {
                onImageCaptured(image)
            } else {
                onCancel()
            }
        }

        func imagePickerControllerDidCancel(_ picker: UIImagePickerController) {
            onCancel()
        }
    }
}
#endif
