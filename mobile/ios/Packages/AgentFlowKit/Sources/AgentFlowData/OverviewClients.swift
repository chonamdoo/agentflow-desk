import AgentFlowDomain
import Foundation

package struct SessionFlowStepDTO: Decodable, Sendable {
    package let id: String?
    package let title: String?
    package let label: String?
    package let owner: String?
    package let ownerName: String?
    package let ownerKind: String?
    package let providerId: String?
    package let assignee: String?
    package let state: String?
    package let status: String?
    package let detail: String?

    package func domain(index: Int) -> SessionFlowStep? {
        let resolvedTitle = [title, label]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first { !$0.isEmpty }
        guard let resolvedTitle else { return nil }
        let resolvedOwner = [ownerName, owner, assignee]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first { !$0.isEmpty } ?? ""
        let resolvedId = id?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedDetail = detail?.trimmingCharacters(in: .whitespacesAndNewlines)
        return SessionFlowStep(
            id: (resolvedId?.isEmpty == false) ? resolvedId! : "step-\(index)",
            title: resolvedTitle,
            owner: resolvedOwner,
            state: SessionFlowStepState.fromWire(state ?? status),
            detail: (resolvedDetail?.isEmpty == false) ? resolvedDetail : nil
        )
    }
}

package struct SessionFlowResponseDTO: Decodable, Sendable {
    package let sessionId: String?
    package let title: String?
    package let steps: [SessionFlowStepDTO]

    private enum CodingKeys: String, CodingKey {
        case sessionId
        case title
        case steps
    }

    package init(from decoder: Decoder) throws {
        if let keyed = try? decoder.container(keyedBy: CodingKeys.self) {
            self.sessionId = try keyed.decodeIfPresent(String.self, forKey: .sessionId)
            self.title = try keyed.decodeIfPresent(String.self, forKey: .title)
            self.steps = try keyed.decodeIfPresent([SessionFlowStepDTO].self, forKey: .steps) ?? []
        } else if let array = try? decoder.singleValueContainer().decode([SessionFlowStepDTO].self) {
            self.sessionId = nil
            self.title = nil
            self.steps = array
        } else {
            self.sessionId = nil
            self.title = nil
            self.steps = []
        }
    }

    package func domain(fallbackSessionId: String) -> SessionFlowSnapshot {
        let mappedSteps = steps.enumerated().compactMap { index, dto in
            dto.domain(index: index)
        }
        let resolvedSessionId = sessionId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedTitle = title?.trimmingCharacters(in: .whitespacesAndNewlines)
        return SessionFlowSnapshot(
            sessionId: (resolvedSessionId?.isEmpty == false) ? resolvedSessionId! : fallbackSessionId,
            title: (resolvedTitle?.isEmpty == false) ? resolvedTitle : nil,
            steps: mappedSteps
        )
    }
}

package struct SessionArtifactDTO: Decodable, Sendable {
    package let id: String
    package let kind: String?
    package let name: String?
    package let mediaType: String?
    package let path: String?
    package let sizeBytes: Int64?
    package let sha256: String?
    package let projectId: String?
    package let sessionId: String?
    package let threadId: String?
    package let itemId: String?
    package let createdAt: String?
    package let isExecutable: Bool?

    package var domain: SessionArtifact {
        let resolvedName = name?.trimmingCharacters(in: .whitespacesAndNewlines)
        let fallbackName = path.map { URL(fileURLWithPath: $0).lastPathComponent } ?? id
        return SessionArtifact(
            id: id,
            kind: kind ?? "file",
            name: (resolvedName?.isEmpty == false) ? resolvedName! : fallbackName,
            mediaType: mediaType ?? "application/octet-stream",
            path: path ?? "",
            sizeBytes: max(0, sizeBytes ?? 0),
            sha256: sha256,
            projectId: projectId,
            sessionId: sessionId,
            threadId: threadId,
            itemId: itemId,
            createdAt: createdAt ?? "",
            isExecutable: isExecutable ?? false
        )
    }
}

package enum SessionArtifactsPayloadDecoder {
    private struct Envelope: Decodable {
        let artifacts: [SessionArtifactDTO]?
    }

    package static func decode(from data: Data) throws -> [SessionArtifact] {
        guard !data.isEmpty,
              let text = String(data: data, encoding: .utf8),
              !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return []
        }
        let decoder = JSONDecoder()
        if let list = try? decoder.decode([SessionArtifactDTO].self, from: data) {
            return list.map(\.domain)
        }
        let envelope = try decoder.decode(Envelope.self, from: data)
        return (envelope.artifacts ?? []).map(\.domain)
    }
}

package enum SessionFlowPayloadDecoder {
    package static func decode(from data: Data, fallbackSessionId: String) -> SessionFlowSnapshot {
        guard !data.isEmpty,
              let text = String(data: data, encoding: .utf8),
              !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              let dto = try? JSONDecoder().decode(SessionFlowResponseDTO.self, from: data) else {
            return .empty(sessionId: fallbackSessionId)
        }
        return dto.domain(fallbackSessionId: fallbackSessionId)
    }
}

extension WorkspaceClient {
    package func fetchSessionFlow(sessionId: String) async throws -> SessionFlowSnapshot {
        try await execute { context in
            let encodedId = try segment(sessionId)
            let (data, response) = try await api.getData(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedId)/flow",
                bearerToken: context.token,
                accept: "application/json",
                cachePolicy: .reloadIgnoringLocalCacheData,
                passthroughStatuses: [404]
            )
            if response.statusCode == 404 {
                return .empty(sessionId: sessionId)
            }
            return SessionFlowPayloadDecoder.decode(from: data, fallbackSessionId: sessionId)
        }
    }

    package func listSessionArtifacts(sessionId: String) async throws -> [SessionArtifact] {
        try await execute { context in
            let (data, response) = try await api.getData(
                baseURL: context.profile.baseURL,
                path: "/api/artifacts",
                queryItems: [
                    URLQueryItem(name: "sessionId", value: sessionId),
                    URLQueryItem(name: "origin", value: "turn")
                ],
                bearerToken: context.token,
                accept: "application/json",
                cachePolicy: .reloadIgnoringLocalCacheData,
                passthroughStatuses: [404]
            )
            if response.statusCode == 404 {
                return []
            }
            return try SessionArtifactsPayloadDecoder.decode(from: data)
        }
    }

    package func fetchArtifactHtmlPreview(
        artifactId: String,
        sessionId: String,
        itemId: String
    ) async throws -> SessionHtmlArtifactPreview {
        guard SessionHtmlArtifactPolicy.isTurnResultId(artifactId),
              SessionHtmlArtifactPolicy.isStrictIdentifier(sessionId),
              SessionHtmlArtifactPolicy.isStrictIdentifier(itemId) else {
            throw SessionHtmlArtifactPreviewError.invalidPayload
        }
        return try await execute { context in
            let encodedId = try segment(artifactId)
            let data: Data
            let response: HTTPURLResponse
            do {
                (data, response) = try await api.getData(
                    baseURL: context.profile.baseURL,
                    path: "/api/artifacts/\(encodedId)",
                    queryItems: [
                        URLQueryItem(name: "view", value: "html-preview"),
                        URLQueryItem(name: "sessionId", value: sessionId),
                        URLQueryItem(name: "itemId", value: itemId)
                    ],
                    bearerToken: context.token,
                    accept: "application/json",
                    additionalHeaders: ["Cache-Control": "no-store"],
                    cachePolicy: .reloadIgnoringLocalCacheData,
                    passthroughStatuses: [400, 403, 404, 409, 413, 422]
                )
            } catch DomainError.unauthorized {
                throw SessionHtmlArtifactPreviewError.unauthorized
            }
            let status = response.statusCode
            if status == 200 {
                return try SessionHtmlArtifactPreview.decodeStrict(
                    from: data,
                    expectedArtifactId: artifactId,
                    expectedSessionId: sessionId,
                    expectedItemId: itemId
                )
            }
            let envelope = try? JSONDecoder().decode(ApiErrorEnvelope.self, from: data)
            let rawCode = envelope?.error?.code?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let code = (rawCode?.isEmpty == false) ? rawCode : nil
            switch status {
            case 401:
                throw SessionHtmlArtifactPreviewError.unauthorized
            case 403:
                if let code, AgentFlowAPIClient.authLossForbiddenCodes.contains(code) {
                    throw SessionHtmlArtifactPreviewError.unauthorized
                }
                throw SessionHtmlArtifactPreviewError.forbidden(code: code)
            case 404:
                throw SessionHtmlArtifactPreviewError.notFound
            case 409:
                throw SessionHtmlArtifactPreviewError.conflict(code: code)
            case 413:
                throw SessionHtmlArtifactPreviewError.tooLarge
            case 400, 422:
                throw SessionHtmlArtifactPreviewError.invalidPayload
            default:
                throw SessionHtmlArtifactPreviewError.failed(
                    statusCode: status,
                    message: envelope?.error?.message ?? "HTTP \(status)"
                )
            }
        }
    }

    package func fetchSessionArtifactContent(
        artifactId: String,
        mediaType: String,
        expectedSizeBytes: Int64 = 0
    ) async throws -> SessionArtifactPreviewContent {
        if let rejection = SessionArtifactPreviewDecoder.sizeLimitRejectionMessage(
            byteCount: expectedSizeBytes,
            mediaType: mediaType
        ) {
            throw SessionArtifactPreviewError.tooLarge(messageKo: rejection)
        }
        return try await execute { context in
            let encodedId = try segment(artifactId)
            let (data, response) = try await api.getData(
                baseURL: context.profile.baseURL,
                path: "/api/artifacts/\(encodedId)",
                bearerToken: context.token,
                accept: "*/*",
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return try SessionArtifactPreviewDecoder.validateAndDecode(
                data: data,
                declaredMediaType: mediaType,
                headerMediaType: response.value(forHTTPHeaderField: "Content-Type")
            )
        }
    }

    package func fetchSessionDiff(sessionId: String) async throws -> [DiffFile] {
        try await execute { context in
            let encodedId = try segment(sessionId)
            let dto: SessionDiffResponseDTO = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedId)/diff",
                body: SessionDiffScopeRequestDTO(kind: "session"),
                bearerToken: context.token
            )
            return DtoMapper.mapDiffFiles(dto)
        }
    }
}
