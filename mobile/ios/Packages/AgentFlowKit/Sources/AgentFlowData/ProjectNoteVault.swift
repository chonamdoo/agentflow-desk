import AgentFlowDomain
import CryptoKit
import Foundation

package struct ProjectNoteUnreadable: Error {
    package init() {}
}

struct ProjectNoteSlot {
    let connection: String
    let name: String
    let key: SymmetricKey

    init(profile: RemoteHostProfile, token: String, project: String) throws {
        let owner = try JSONEncoder().encode(
            ["project-note-v1", profile.id, profile.baseURL.absoluteString, profile.environmentId ?? "", project]
        )
        connection = RoomDeliveryKey.routeDigest(profile: profile)
        name = SHA256.hash(data: owner).map { String(format: "%02x", $0) }.joined()
        key = HKDF<SHA256>.deriveKey(
            inputKeyMaterial: SymmetricKey(data: Data(token.utf8)), info: owner, outputByteCount: 32
        )
    }
}

struct ProjectNoteVault: Sendable {
    private let directory: URL
    private let files = LiveRoomOutboxFileSystem()

    init(directory: URL = URL.applicationSupportDirectory.appending(path: "ProjectNotes")) {
        self.directory = directory
    }

    private func file(_ slot: ProjectNoteSlot) -> URL {
        directory.appending(path: slot.connection).appending(path: slot.name)
    }

    func read(_ slot: ProjectNoteSlot) throws -> String {
        guard files.fileExists(at: file(slot)) else { return "" }
        guard let stored = try? files.readFile(at: file(slot)),
              let box = try? AES.GCM.SealedBox(combined: stored),
              let plain = try? AES.GCM.open(box, using: slot.key) else { throw ProjectNoteUnreadable() }
        return String(decoding: plain, as: UTF8.self)
    }

    func write(_ text: String, to slot: ProjectNoteSlot) throws {
        guard try read(slot) != text else { return }
        guard !text.isEmpty else { return try remove(slot) }
        guard let sealed = try AES.GCM.seal(Data(text.utf8), using: slot.key).combined else {
            throw DomainError.invalidInput("메모를 보호하지 못했어요.")
        }
        try files.writeEncryptedFile(sealed, to: file(slot))
    }

    func remove(_ slot: ProjectNoteSlot) throws {
        guard files.fileExists(at: file(slot)) else { return }
        try files.removeFile(at: file(slot))
    }

    func clear(profile: RemoteHostProfile) throws {
        let folder = directory.appending(path: RoomDeliveryKey.routeDigest(profile: profile))
        guard files.fileExists(at: folder) else { return }
        try files.removeDirectory(at: folder)
    }
}

extension RemoteProfileStore {
    private func noteSlot(_ project: String, on host: RemoteHostProfile) throws -> ProjectNoteSlot {
        guard let current = savedProfile(id: host.id),
              current.baseURL == host.baseURL,
              current.environmentId == host.environmentId,
              let token = try resolveToken(for: host.id), !token.isEmpty else {
            throw DomainError.noActiveProfile
        }
        return try ProjectNoteSlot(profile: current, token: token, project: project)
    }

    func projectNote(_ project: String, on host: RemoteHostProfile) throws -> String {
        try noteVault.read(noteSlot(project, on: host))
    }

    func saveProjectNote(_ text: String, for project: String, on host: RemoteHostProfile) throws {
        try noteVault.write(text, to: noteSlot(project, on: host))
    }

    func eraseProjectNote(_ project: String, on host: RemoteHostProfile, ifStill sent: String?) throws {
        let slot = try noteSlot(project, on: host)
        if let sent, try noteVault.read(slot) != sent { return }
        try noteVault.remove(slot)
    }
}

extension WorkspaceClient {
    package func projectNote(_ project: String) async throws -> String {
        try await profiles.projectNote(project, on: host)
    }

    package func saveProjectNote(_ text: String, for project: String) async throws {
        try await profiles.saveProjectNote(text, for: project, on: host)
    }

    package func eraseProjectNote(_ project: String, ifStill sent: String? = nil) async throws {
        try await profiles.eraseProjectNote(project, on: host, ifStill: sent)
    }
}
