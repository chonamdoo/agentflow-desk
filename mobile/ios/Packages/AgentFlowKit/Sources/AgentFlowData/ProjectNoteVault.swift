import AgentFlowDomain
import CryptoKit
import Foundation

package enum ProjectNoteVault {
    package static let directory = URL.applicationSupportDirectory.appending(path: "ProjectNotes")
}

extension WorkspaceClient {
    package func projectNote(_ project: String, in directory: URL) async throws -> String {
        let slot = try await noteSlot(project, in: directory)
        guard FileManager.default.fileExists(atPath: slot.file.path) else { return "" }
        let stored = try Data(contentsOf: slot.file)
        guard let box = try? AES.GCM.SealedBox(combined: stored),
              let plain = try? AES.GCM.open(box, using: slot.key) else { return "" }
        return String(decoding: plain, as: UTF8.self)
    }

    package func saveProjectNote(_ text: String, for project: String, in directory: URL) async throws {
        let slot = try await noteSlot(project, in: directory)
        guard !text.isEmpty else {
            if FileManager.default.fileExists(atPath: slot.file.path) {
                try FileManager.default.removeItem(at: slot.file)
            }
            return
        }
        guard let sealed = try AES.GCM.seal(Data(text.utf8), using: slot.key).combined else {
            throw DomainError.invalidInput("메모를 보호하지 못했어요.")
        }
        try LiveRoomOutboxFileSystem().writeEncryptedFile(sealed, to: slot.file)
    }

    private func noteSlot(_ project: String, in directory: URL) async throws -> (file: URL, key: SymmetricKey) {
        let context = try await profiles.boundRequestContext(for: host, requireWrite: false)
        guard let token = context.token else { throw DomainError.noActiveProfile }
        let owner = try JSONEncoder().encode(
            ["project-note-v1", host.id, host.baseURL.absoluteString, host.environmentId ?? "", project]
        )
        let name = SHA256.hash(data: owner).map { String(format: "%02x", $0) }.joined()
        let key = HKDF<SHA256>.deriveKey(
            inputKeyMaterial: SymmetricKey(data: Data(token.utf8)), info: owner, outputByteCount: 32
        )
        return (directory.appending(path: name), key)
    }
}
