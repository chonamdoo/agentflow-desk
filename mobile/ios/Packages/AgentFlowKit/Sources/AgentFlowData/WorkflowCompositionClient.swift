import AgentFlowAGUI
import AgentFlowDomain
import Foundation

package struct WorkflowCompositionClient: Sendable {
    let api: AgentFlowAPIClient
    let profiles: RemoteProfileStore
    let host: RemoteHostProfile

    private func execute<T: Sendable>(
        write: Bool = false,
        operation: (HostRequestContext) async throws -> T
    ) async throws -> T {
        let context = try await profiles.boundRequestContext(for: host, requireWrite: write)
        return try await profiles.executeIsolated(context: context, operation: operation)
    }

    private func segment(_ id: String) throws -> String {
        guard let value = RemoteHostProfile.encodePathSegment(id) else {
            throw DomainError.invalidInput("작업 흐름 식별자를 확인하세요.")
        }
        return value
    }

    package func list(projectId: String) async throws -> AfCompositionList {
        try await execute { context in
            let dto: CompositionListResponseDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/af/compositions",
                queryItems: [URLQueryItem(name: "project", value: projectId)],
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return dto.domain(fallbackProject: projectId)
        }
    }

    package func check(projectId: String, yaml: String) async throws -> AfCompositionCheckResult {
        try await execute(write: true) { context in
            struct Body: Encodable, Sendable {
                let project: String
                let yaml: String
            }
            let dto: CompositionCheckResponseDTO = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/af/compositions/check",
                body: Body(project: projectId, yaml: yaml),
                bearerToken: context.token
            )
            return dto.domain
        }
    }

    package func save(
        projectId: String,
        id: String,
        yaml: String,
        expectedSha256: String?
    ) async throws -> AfCompositionItem {
        try await execute(write: true) { context in
            struct Body: Encodable, Sendable {
                let project: String
                let yaml: String
                let expectedSha256: String?
            }
            struct Envelope: Decodable, Sendable {
                let item: CompositionItemDTO?
                let ok: Bool?
            }
            let encodedId = try segment(id)
            let dto: Envelope = try await api.put(
                baseURL: context.profile.baseURL,
                path: "/api/af/compositions/\(encodedId)",
                body: Body(project: projectId, yaml: yaml, expectedSha256: expectedSha256),
                bearerToken: context.token
            )
            if let item = dto.item {
                return item.domain
            }
            return AfCompositionItem(id: id, source: "custom", valid: true, yaml: yaml, sha256: nil)
        }
    }

    package func start(
        projectId: String,
        composition: String?,
        prompt: String? = nil,
        managed: Bool = false
    ) async throws -> AfStartOutcome {
        try await execute(write: true) { context in
            struct Body: Encodable, Sendable {
                let project: String
                let composition: String?
                let prompt: String?
                let managed: Bool
            }
            struct Receipt: Decodable, Sendable {
                let ok: Bool?
                let code: Int?
                let runId: String?
                let run: String?
                let stdout: String?
                let stderr: String?
                let error: ApiErrorEnvelope.Detail?
            }
            let trimmedPrompt = prompt?.trimmingCharacters(in: .whitespacesAndNewlines)
            let cleanPrompt = (trimmedPrompt?.isEmpty == false) ? trimmedPrompt : nil
            let cleanComposition = composition?.trimmingCharacters(in: .whitespacesAndNewlines)
            let body = Body(
                project: projectId,
                composition: (cleanComposition?.isEmpty == false) ? cleanComposition : nil,
                prompt: cleanPrompt,
                managed: managed
            )
            let receipt: Receipt = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/af/start",
                body: body,
                bearerToken: context.token
            )
            if let error = receipt.error {
                let code = error.code ?? "af_start_failed"
                let message = AfCompositionStartGate.refusalMessageKo(code: code, fallback: error.message ?? "")
                throw DomainError.serverRefused(code: code, message: message)
            }
            if let exitCode = receipt.code, exitCode != 0 {
                let detail = [receipt.stderr, receipt.stdout]
                    .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                    .first { !$0.isEmpty }
                throw DomainError.serverRefused(
                    code: "af_start_failed",
                    message: detail ?? "작업 흐름을 시작하지 못했습니다. (종료 코드 \(exitCode))"
                )
            }
            let ok = receipt.ok ?? (receipt.code == 0 || receipt.runId != nil || receipt.run != nil)
            guard ok else {
                throw DomainError.serverRefused(code: "af_start_failed", message: "작업 흐름 시작 결과를 확인하지 못했습니다.")
            }
            return AfStartOutcome(
                ok: true,
                runId: receipt.runId ?? receipt.run,
                message: nil
            )
        }
    }
}

package struct TeamCompositionPinDTO: Decodable, Sendable {
    let kind: String?
    let id: String?
    let version: UInt64?
    let selector: String?
    let path: String?
    let blobDigest: String?
    let label: String?
    let routable: Bool?
    let reason: String?
    let source: String?

    package var domain: TeamCompositionPin {
        let resolvedSource = (source?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false)
            ? source!
            : TeamCompositionPin.defaultSource
        switch kind?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "id":
            guard let id, !id.isEmpty, let version else { return .unknown }
            let resolvedLabel = (label?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false)
                ? label!
                : "\(id)@\(version)"
            return .id(
                id: id,
                version: version,
                selector: selector,
                label: resolvedLabel,
                routable: routable ?? false,
                reason: reason,
                source: resolvedSource
            )
        case "path":
            guard let path, !path.isEmpty else { return .unknown }
            let resolvedLabel = (label?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false)
                ? label!
                : path
            return .path(
                path: path,
                blobDigest: blobDigest ?? "",
                label: resolvedLabel,
                routable: routable ?? false,
                reason: reason,
                source: resolvedSource
            )
        case "invalid":
            let resolvedLabel = (label?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false)
                ? label!
                : resolvedSource
            return .invalid(
                label: resolvedLabel,
                routable: false,
                reason: reason,
                source: resolvedSource
            )
        default:
            return .unknown
        }
    }
}

package struct TeamPinConflictDTO: Decodable, Sendable {
    let code: String
    let message: String
    let pinnedLabel: String?
    let routable: Bool?

    package var domain: TeamPinConflict {
        TeamPinConflict(
            code: code,
            message: message,
            pinnedLabel: pinnedLabel ?? "",
            routable: routable ?? false
        )
    }
}

package struct CompositionItemDTO: Decodable, Sendable {
    let id: String
    let name: String?
    let source: String?
    let version: UInt64?
    let valid: Bool?
    let yaml: String?
    let sha256: String?
    let path: String?
    let hasActiveRun: Bool?
    let pinned: Bool?
    let selectable: Bool?
    let blockedReason: String?
    let teamPinConflict: TeamPinConflictDTO?

    package var domain: AfCompositionItem {
        AfCompositionItem(
            id: id,
            name: name,
            source: source,
            version: version,
            valid: valid ?? true,
            yaml: yaml,
            sha256: sha256,
            path: path,
            hasActiveRun: hasActiveRun,
            pinned: pinned ?? false,
            selectable: selectable,
            blockedReason: blockedReason,
            teamPinConflict: teamPinConflict?.domain
        )
    }
}

package struct CompositionListResponseDTO: Decodable, Sendable {
    let project: String?
    let hasLiveRuns: Bool?
    let activeRunCount: Int?
    let pinnedComposition: TeamCompositionPinDTO?
    let builtins: [CompositionItemDTO]?
    let customs: [CompositionItemDTO]?

    package func domain(fallbackProject: String) -> AfCompositionList {
        AfCompositionList(
            project: project ?? fallbackProject,
            hasLiveRuns: hasLiveRuns ?? false,
            activeRunCount: activeRunCount ?? 0,
            pinnedComposition: pinnedComposition?.domain,
            builtins: (builtins ?? []).map(\.domain),
            customs: (customs ?? []).map(\.domain)
        )
    }
}

package struct CompositionCheckResponseDTO: Decodable, Sendable {
    let valid: Bool?
    let ok: Bool?
    let errors: [JsonValue]?
    let message: String?
    let sha256: String?

    package var domain: AfCompositionCheckResult {
        let parsedErrors: [String] = (errors ?? []).compactMap { value in
            if let text = value.stringValue, !text.isEmpty { return text }
            if let msg = value.objectValue?["message"]?.stringValue, !msg.isEmpty { return msg }
            return nil
        }
        let fallbackErrors: [String]
        if parsedErrors.isEmpty, let message, !message.isEmpty, (valid ?? ok) != true {
            fallbackErrors = [message]
        } else {
            fallbackErrors = parsedErrors
        }
        return AfCompositionCheckResult(
            valid: valid ?? ok ?? fallbackErrors.isEmpty,
            errors: fallbackErrors,
            sha256: sha256
        )
    }
}

extension WorkspaceClient {
    package func workflowCompositionClient() -> WorkflowCompositionClient {
        WorkflowCompositionClient(api: api, profiles: profiles, host: host)
    }

    package func commitSessionGit(
        sessionId: String,
        request: SessionGitCommitRequest
    ) async throws -> SessionGitCommitOutcome {
        try await execute(write: true) { context in
            struct Receipt: Decodable, Sendable {
                let ok: Bool?
                let sha: String?
                let commitSha: String?
                let message: String?
            }
            let encodedId = try segment(sessionId)
            let receipt: Receipt = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedId)/git/commit",
                body: request,
                bearerToken: context.token
            )
            let sha = receipt.commitSha ?? receipt.sha ?? ""
            guard receipt.ok == true else {
                throw DomainError.serverRefused(code: "git_commit_failed", message: "커밋 완료를 확인하지 못했습니다.")
            }
            return SessionGitCommitOutcome(
                ok: true,
                sha: sha,
                message: receipt.message ?? request.message
            )
        }
    }

    package func pushSessionGit(
        sessionId: String,
        request: SessionGitPushRequest
    ) async throws -> SessionGitPushOutcome {
        try await execute(write: true) { context in
            struct Receipt: Decodable, Sendable {
                let ok: Bool?
                let remote: String?
                let branch: String?
            }
            let encodedId = try segment(sessionId)
            let receipt: Receipt = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedId)/git/push",
                body: request,
                bearerToken: context.token
            )
            guard receipt.ok == true else {
                throw DomainError.serverRefused(code: "git_push_failed", message: "푸시 완료를 확인하지 못했습니다.")
            }
            return SessionGitPushOutcome(
                ok: true,
                remote: receipt.remote ?? request.remote ?? "origin",
                branch: receipt.branch ?? request.branch
            )
        }
    }
}
