import AgentFlowDomain
import Foundation

package enum FileRestoreBlock: Sendable, Equatable, CaseIterable {
    case notAvailable
    case busy
    case noAnswerYet
    case archived
    case folderRemoved
}

package struct FileRestorePoint: Identifiable, Sendable, Equatable {
    package let turnID: String
    package let title: String
    package let date: Date?

    package init(turnID: String, title: String, date: Date?) {
        self.turnID = turnID
        self.title = title
        self.date = date
    }

    package var id: String { turnID }
}

package struct FileRestoreTimeline: Sendable, Equatable {
    package let points: [FileRestorePoint]
    package let block: FileRestoreBlock?

    package init(points: [FileRestorePoint], block: FileRestoreBlock?) {
        self.points = points
        self.block = block
    }
}

package enum FileRestoreResult: Sendable, Equatable {
    case done(restored: Int, deleted: Int)
    case refused(String)
    case unknown
}

package protocol FileRestoreService: Sendable {
    func timeline(sessionID: String) async throws -> FileRestoreTimeline
    func restore(sessionID: String, turnID: String) async throws -> FileRestoreResult
}

package enum FileRestoreReason {
    private static let noGit = "Git으로 관리하는 폴더에서 한 대화만 파일을 되돌릴 수 있어요."
    private static let folderLost = "이 대화의 작업 폴더를 쓸 수 없어 되돌리지 않았어요."
    private static let viewOnly = "이 연결에는 되돌릴 권한이 없어요. 컴퓨터에서 이 휴대폰의 권한을 확인해 주세요."
    package static let checkConnection = "연결을 확인하고 다시 시도해 주세요."
    package static let signedOut = "연결이 풀렸어요. 컴퓨터와 다시 연결해 주세요."

    private static let byCode = [
        "turn_running": "답변이 진행 중이라 되돌리지 않았어요. 끝나거나 멈춘 뒤에 다시 눌러 주세요.",
        "session_archived": "보관한 대화라 되돌리지 않았어요.",
        "session_read_only": "읽기만 하는 대화라 파일을 되돌릴 수 없어요.",
        "worktree_removed": "이 대화의 작업 폴더가 지워져 되돌릴 수 없어요.",
        "worktree_retiring": "작업 폴더를 정리하는 중이라 되돌리지 않았어요.",
        "af_worktree_forbidden": folderLost,
        "worktree_binding_mismatch": folderLost,
        "workspace_lease_timeout": "다른 일이 같은 폴더를 쓰고 있어 되돌리지 않았어요. 잠시 뒤에 다시 눌러 주세요.",
        "restore_failed": "되돌리다가 멈췄어요. 일부 파일이 이미 바뀌었을 수 있으니 컴퓨터에서 확인해 주세요.",
        "checkpoint_not_found": "그 시점의 기록을 찾지 못해 되돌리지 않았어요.",
        "no_baseline": "그 답변보다 앞선 기록이 없어 되돌리지 않았어요.",
        "not_a_git_repo": noGit,
        "af_session_unsupported": noGit,
        "everyday_session_no_git": noGit,
        "shutting_down": "컴퓨터의 Desk가 꺼지는 중이라 되돌리지 않았어요.",
        "forbidden": viewOnly,
        "mobile_readonly": viewOnly,
        "mobile_scope_denied": viewOnly,
        "readonly_forbidden": viewOnly
    ]

    static func words(code: String?, message: String?, status: Int?) -> String {
        guard let code, !code.isEmpty else {
            return status.map { "요청을 처리하지 못했어요 (HTTP \($0))." } ?? checkConnection
        }
        if let known = byCode[code] { return known }
        return UserFacingCopy.refusalMessageKo(code: code, fallback: message ?? code)
    }

    package static func reading(_ error: any Error) -> String {
        guard let error = error as? DomainError else { return checkConnection }
        switch error {
        case .serverRefused(let code, let message):
            return words(code: code, message: message, status: nil)
        case .transportFailure:
            return "연결이 끊겨 시점을 불러오지 못했어요. 다시 시도해 주세요."
        case .networkFailure:
            return "서버 응답을 읽지 못했어요. 다시 시도해 주세요."
        case .unauthorized:
            return signedOut
        case .keychainLocked, .invalidInput:
            return error.localizedDescription
        default:
            return checkConnection
        }
    }

    static func notSent(_ error: any Error) -> String {
        guard let error = error as? DomainError else { return checkConnection }
        switch error {
        case .serverRefused(let code, let message):
            return words(code: code, message: message, status: nil)
        case .keychainLocked, .invalidInput:
            return error.localizedDescription
        default:
            return checkConnection
        }
    }
}

struct FileRestoreCheckpoint: Decodable, Sendable {
    let index: Int
    let turnId: String?
    let createdAt: FlexibleTimestamp?
}

struct FileRestoreDetail: Decodable, Sendable {
    struct Present: Decodable, Sendable {
        init(from decoder: any Decoder) throws {}
    }

    struct Session: Decodable, Sendable {
        let role: String?
        let status: String?
        let archivedAt: Present?
        let worktreeRemovedAt: Present?
        let afRun: Present?
    }

    struct Item: Decodable, Sendable {
        private enum Field: String, CodingKey { case turnId, position, createdAt, item }
        private enum Body: String, CodingKey { case kind, input, text }

        let turnID: String?
        let position: Double
        let date: Date?
        let words: String?

        init(from decoder: any Decoder) throws {
            let fields = try decoder.container(keyedBy: Field.self)
            turnID = try? fields.decode(String.self, forKey: .turnId)
            position = (try? fields.decode(Double.self, forKey: .position)) ?? 0
            guard let body = try? fields.nestedContainer(keyedBy: Body.self, forKey: .item),
                  (try? body.decode(String.self, forKey: .kind)) == "user_message" else {
                date = nil
                words = nil
                return
            }
            let input = try? body.nestedContainer(keyedBy: Body.self, forKey: .input)
            date = (try? fields.decode(FlexibleTimestamp.self, forKey: .createdAt))?.date
            words = (try? input?.decode(String.self, forKey: .text)) ?? (try? body.decode(String.self, forKey: .text)) ?? ""
        }
    }

    let session: Session
    let items: [Item]?

    func timeline(_ checkpoints: [FileRestoreCheckpoint]) -> FileRestoreTimeline {
        let said = (items ?? []).filter { $0.words != nil }.sorted { $0.position < $1.position }
        var started: [String: Item] = [:]
        for item in said {
            guard let turn = item.turnID, started[turn] == nil else { continue }
            started[turn] = item
        }
        var seen: Set<String?> = []
        let points = checkpoints.sorted { $0.index < $1.index }
            .filter { seen.insert($0.turnId).inserted }
            .dropFirst()
            .compactMap { checkpoint -> FileRestorePoint? in
                guard let turn = checkpoint.turnId, !turn.isEmpty else { return nil }
                let first = started[turn]
                return FileRestorePoint(
                    turnID: turn,
                    title: Self.headline(first?.words ?? ""),
                    date: first?.date ?? checkpoint.createdAt?.date
                )
            }
        return FileRestoreTimeline(
            points: Array(points.reversed()),
            block: block(hasPoints: !points.isEmpty, neverSaved: checkpoints.isEmpty && !said.isEmpty)
        )
    }

    private func block(hasPoints: Bool, neverSaved: Bool) -> FileRestoreBlock? {
        if session.role?.lowercased() != "agent" || session.afRun != nil { return .notAvailable }
        if session.archivedAt != nil { return .archived }
        if session.worktreeRemovedAt != nil { return .folderRemoved }
        if ["running", "waiting"].contains(session.status ?? "") { return .busy }
        if hasPoints { return nil }
        return neverSaved ? .notAvailable : .noAnswerYet
    }

    private static func headline(_ text: String) -> String {
        text.split(whereSeparator: \.isNewline)
            .map { $0.split(whereSeparator: \.isWhitespace).joined(separator: " ") }
            .first { !$0.isEmpty } ?? ""
    }
}

package struct FileRestoreClient: FileRestoreService {
    private struct Checkpoints: Decodable, Sendable {
        let checkpoints: [FileRestoreCheckpoint]
    }

    private struct Request: Encodable, Sendable {
        let turnId: String
    }

    private struct Changed: Decodable, Sendable {
        let restored: [String]
        let deleted: [String]
    }

    private static let refusedWhileClosing = "shutting_down"

    let api: AgentFlowAPIClient
    let profiles: RemoteProfileStore
    let host: RemoteHostProfile

    private func path(_ sessionID: String) throws -> String {
        guard let segment = RemoteHostProfile.encodePathSegment(sessionID) else {
            throw DomainError.invalidInput("대상을 확인하세요.")
        }
        return "/api/sessions/\(segment)"
    }

    package func timeline(sessionID: String) async throws -> FileRestoreTimeline {
        let path = try self.path(sessionID)
        let context = try await profiles.boundRequestContext(for: host, requireWrite: false)
        return try await profiles.executeIsolated(context: context) { context in
            async let saved: Checkpoints = api.get(
                baseURL: context.profile.baseURL, path: path + "/checkpoints", bearerToken: context.token
            )
            async let detail: FileRestoreDetail = api.get(
                baseURL: context.profile.baseURL, path: path, bearerToken: context.token
            )
            return try await detail.timeline(saved.checkpoints)
        }
    }

    package func restore(sessionID: String, turnID: String) async throws -> FileRestoreResult {
        let target: String
        let context: HostRequestContext
        do {
            target = try self.path(sessionID) + "/restore"
            context = try await profiles.boundRequestContext(for: host, requireWrite: true)
        } catch {
            return .refused(FileRestoreReason.notSent(error))
        }
        do {
            let answer = try await api.postRawAllowingStatuses(
                baseURL: context.profile.baseURL, path: target, body: Request(turnId: turnID),
                bearerToken: context.token, acceptedErrorStatuses: Set(400...599)
            )
            return Self.result(status: answer.statusCode, data: answer.data)
        } catch DomainError.unauthorized {
            throw DomainError.unauthorized
        } catch DomainError.serverRefused(let code, let message) {
            return .refused(FileRestoreReason.words(code: code, message: message, status: nil))
        } catch DomainError.invalidInput(let message) {
            return .refused(message)
        } catch DomainError.transportFailure(let kind, _) where kind.requestNeverLeftDevice {
            return .refused("컴퓨터에 연결하지 못해 되돌리지 않았어요. 연결을 확인하고 다시 눌러 주세요.")
        } catch {
            return .unknown
        }
    }

    private static func result(status: Int, data: Data) -> FileRestoreResult {
        let decoder = JSONDecoder()
        if (200..<300).contains(status) {
            guard let changed = try? decoder.decode(Changed.self, from: data) else { return .unknown }
            return .done(restored: changed.restored.count, deleted: changed.deleted.count)
        }
        let error = (try? decoder.decode(ApiErrorEnvelope.self, from: data))?.error
        if status >= 500 && error?.code != refusedWhileClosing { return .unknown }
        return .refused(FileRestoreReason.words(code: error?.code, message: error?.message, status: status))
    }
}

extension WorkspaceClient {
    package func fileRestoreClient() -> FileRestoreClient {
        FileRestoreClient(api: api, profiles: profiles, host: host)
    }
}
