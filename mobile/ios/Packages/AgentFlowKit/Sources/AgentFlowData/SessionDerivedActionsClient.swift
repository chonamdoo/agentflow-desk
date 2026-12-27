import AgentFlowDomain
import Foundation

extension WorkspaceClient {
    package struct SessionPromoteContext: Sendable {
        package let capabilities: PhaseBServerCapabilities
        package let everydaySessions: [ProjectSessionSummary]

        package init(
            capabilities: PhaseBServerCapabilities,
            everydaySessions: [ProjectSessionSummary]
        ) {
            self.capabilities = capabilities
            self.everydaySessions = everydaySessions
        }
    }

    package func sessionPromoteContext() async throws -> SessionPromoteContext {
        try await execute { context in
            let snapshot: SnapshotResponseDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/snapshot",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return SessionPromoteContext(
                capabilities: DtoMapper.mapPhaseBCapabilities(snapshot.capabilities),
                everydaySessions: DtoMapper.mapEverydaySessions(snapshot)
            )
        }
    }

    package func sessionCapabilities() async throws -> PhaseBServerCapabilities {
        try await execute { context in
            struct Envelope: Decodable, Sendable {
                let capabilities: SnapshotResponseDTO.CapabilitiesEnvelopeDTO?
            }
            let envelope: Envelope = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/snapshot",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return DtoMapper.mapPhaseBCapabilities(envelope.capabilities)
        }
    }

    package func fetchSessionQueuedMessages(sessionId: String) async throws -> [QueuedSessionMessage] {
        try await execute { context in
            let encodedId = try segment(sessionId)
            let data = try await api.getData(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedId)",
                bearerToken: context.token,
                accept: "application/json"
            ).data
            let detail = try SessionDetailResponseDTO.isolatingGenuiBlocks(in: data) {
                try api.decode(SessionDetailResponseDTO.self, from: $0)
            }
            return (detail.queuedMessages ?? []).map {
                DtoMapper.mapQueuedMessage($0, fallbackSessionId: sessionId)
            }
        }
    }

    package func promoteSession(
        sessionId: String,
        request: SessionPromoteRequest
    ) async throws -> SessionPromoteOutcome {
        try await execute(write: true) { context in
            struct Body: Encodable, Sendable {
                let target: String
                let title: String?
                let filename: String?
                let projectId: String?
            }
            struct Receipt: Decodable, Sendable {
                let target: String
                let fileName: String?
                let path: String?
                let markdown: String?
                let action: String?
                let projectId: String?
                let projectPath: String?
                let title: String?
                let prdMarkdown: String?
                let prdPath: String?
            }
            let encodedId = try segment(sessionId)
            let receipt: Receipt = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedId)/promote",
                body: Body(
                    target: request.target.rawValue,
                    title: request.title,
                    filename: request.filename,
                    projectId: request.projectId
                ),
                bearerToken: context.token
            )
            let target = SessionPromoteTarget(rawValue: receipt.target) ?? request.target
            guard (target == .project ? receipt.prdPath : receipt.path)?.isEmpty == false else {
                throw DomainError.invalidInput("저장된 파일 경로를 확인하지 못했어요. 다시 시도해 주세요.")
            }
            return SessionPromoteOutcome(
                target: target,
                fileName: receipt.fileName,
                path: receipt.path,
                markdown: receipt.markdown,
                action: receipt.action,
                projectId: receipt.projectId,
                projectPath: receipt.projectPath,
                title: receipt.title,
                prdMarkdown: receipt.prdMarkdown,
                prdPath: receipt.prdPath
            )
        }
    }

    package func fetchSessionCheckpoints(sessionId: String) async throws -> [SessionCheckpoint] {
        try await execute { context in
            struct CheckpointDTO: Decodable, Sendable {
                let sessionId: String?
                let sessionIdSnake: String?
                let index: Int
                let ref: String
                let commit: String
                let turnId: String?
                let turnIdSnake: String?
                let createdAt: String?
                let createdAtSnake: String?

                private enum CodingKeys: String, CodingKey {
                    case sessionId
                    case sessionIdSnake = "session_id"
                    case index
                    case ref
                    case commit
                    case turnId
                    case turnIdSnake = "turn_id"
                    case createdAt
                    case createdAtSnake = "created_at"
                }
            }
            struct Envelope: Decodable, Sendable {
                let checkpoints: [CheckpointDTO]?
            }
            let encodedId = try segment(sessionId)
            let envelope: Envelope = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedId)/checkpoints",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return (envelope.checkpoints ?? []).map { dto in
                SessionCheckpoint(
                    sessionId: dto.sessionId ?? dto.sessionIdSnake ?? sessionId,
                    index: dto.index,
                    ref: dto.ref,
                    commit: dto.commit,
                    turnId: dto.turnId ?? dto.turnIdSnake,
                    createdAt: dto.createdAt ?? dto.createdAtSnake
                )
            }
        }
    }

    package func restoreSessionFiles(
        sessionId: String,
        request: SessionRestoreRequest
    ) async throws -> SessionRestoreOutcome {
        guard request.isValid else {
            throw DomainError.invalidInput("체크포인트 번호 또는 답변 ID 중 하나만 지정해 주세요.")
        }
        return try await execute(write: true) { context in
            struct Body: Encodable, Sendable {
                let turnId: String?
                let index: Int?
                let paths: [String]?

                private enum CodingKeys: String, CodingKey {
                    case turnId, index, paths
                }

                func encode(to encoder: Encoder) throws {
                    var container = encoder.container(keyedBy: CodingKeys.self)
                    if let turnId {
                        try container.encode(turnId, forKey: .turnId)
                    }
                    if let index {
                        try container.encode(index, forKey: .index)
                    }
                    if let paths, !paths.isEmpty {
                        try container.encode(paths, forKey: .paths)
                    }
                }
            }
            struct Receipt: Decodable, Sendable {
                let index: Int
                let restored: [String]?
                let deleted: [String]?
                let lessonCaptureFailed: Bool?
            }
            let encodedId = try segment(sessionId)
            let receipt: Receipt = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedId)/restore",
                body: Body(
                    turnId: request.turnId,
                    index: request.index,
                    paths: request.paths.isEmpty ? nil : request.paths
                ),
                bearerToken: context.token
            )
            return SessionRestoreOutcome(
                index: receipt.index,
                restored: receipt.restored ?? [],
                deleted: receipt.deleted ?? [],
                lessonCaptureFailed: receipt.lessonCaptureFailed ?? false
            )
        }
    }
}
