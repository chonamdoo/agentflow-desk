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

    package struct SaveBody: Encodable, Sendable {
        package let project: String
        package let yaml: String
        package let expectedSha256: String?

        private enum CodingKeys: String, CodingKey {
            case project
            case yaml
            case expectedSha256
        }

        package func encode(to encoder: Encoder) throws {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encode(project, forKey: .project)
            try container.encode(yaml, forKey: .yaml)
            if let expectedSha256 {
                try container.encode(expectedSha256, forKey: .expectedSha256)
            } else {
                try container.encodeNil(forKey: .expectedSha256)
            }
        }
    }

    package func save(
        projectId: String,
        id: String,
        yaml: String,
        expectedSha256: String?
    ) async throws -> AfCompositionSaveOutcome {
        try await execute(write: true) { context in
            let encodedId = try segment(id)
            let dto: CompositionSaveResponseDTO = try await api.put(
                baseURL: context.profile.baseURL,
                path: "/api/af/compositions/\(encodedId)",
                body: SaveBody(project: projectId, yaml: yaml, expectedSha256: expectedSha256),
                bearerToken: context.token
            )
            return dto.domain(fallbackId: id)
        }
    }

    package struct StartBody: Encodable, Sendable {
        package let project: String
        package let title: String
        package let task: String
        package let composition: String?
        package let requestId: String
        package let managed: Bool

        private enum CodingKeys: String, CodingKey {
            case project
            case title
            case task
            case composition
            case requestId
            case managed
        }

        package func encode(to encoder: Encoder) throws {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encode(project, forKey: .project)
            try container.encode(title, forKey: .title)
            try container.encode(task, forKey: .task)
            try container.encodeIfPresent(composition, forKey: .composition)
            try container.encode(requestId, forKey: .requestId)
            if managed {
                try container.encode(true, forKey: .managed)
            }
        }
    }

    package func start(
        projectId: String,
        title: String,
        task: String,
        composition: String?,
        requestId: String = UUID().uuidString.lowercased(),
        managed: Bool = false
    ) async throws -> AfStartOutcome {
        let trimmedTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedTask = task.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedTitle.isEmpty else {
            throw DomainError.invalidInput("작업 제목을 입력하세요.")
        }
        guard !trimmedTask.isEmpty else {
            throw DomainError.invalidInput("작업 내용을 입력하세요.")
        }
        let cleanComposition = composition?.trimmingCharacters(in: .whitespacesAndNewlines)
        let body = StartBody(
            project: projectId,
            title: trimmedTitle,
            task: trimmedTask,
            composition: (cleanComposition?.isEmpty == false) ? cleanComposition : nil,
            requestId: requestId,
            managed: managed
        )
        return try await execute(write: true) { context in
            let response = try await api.postRawAllowingStatuses(
                baseURL: context.profile.baseURL,
                path: "/api/af/start",
                body: body,
                bearerToken: context.token,
                acceptedErrorStatuses: [409, 422]
            )
            return try Self.parseStartResponse(data: response.data, statusCode: response.statusCode)
        }
    }

    package static func parseStartResponse(data: Data, statusCode: Int) throws -> AfStartOutcome {
        struct Diagnostic: Decodable, Sendable {
            let code: String?
            let message: String?
        }
        struct Receipt: Decodable, Sendable {
            let ok: Bool?
            let code: Int?
            let runId: String?
            let run: String?
            let stdout: String?
            let stderr: String?
            let error: ApiErrorEnvelope.Detail?
            let diagnostic: Diagnostic?
        }
        let receipt = (try? JSONDecoder().decode(Receipt.self, from: data))
        if !(200..<300).contains(statusCode) {
            let rawCode = receipt?.diagnostic?.code
                ?? receipt?.error?.code
                ?? "af_start_failed"
            let rawMessage = receipt?.diagnostic?.message
                ?? receipt?.error?.message
                ?? receipt?.stderr
                ?? ""
            throw DomainError.serverRefused(
                code: rawCode,
                message: AfCompositionStartGate.refusalMessageKo(code: rawCode, fallback: rawMessage)
            )
        }
        guard let receipt else {
            throw DomainError.serverRefused(code: "af_start_failed", message: "작업 흐름 시작 응답을 읽지 못했습니다.")
        }
        if let diagnostic = receipt.diagnostic, let code = diagnostic.code, !code.isEmpty {
            throw DomainError.serverRefused(
                code: code,
                message: AfCompositionStartGate.refusalMessageKo(code: code, fallback: diagnostic.message ?? "")
            )
        }
        if let error = receipt.error {
            let code = error.code ?? "af_start_failed"
            throw DomainError.serverRefused(
                code: code,
                message: AfCompositionStartGate.refusalMessageKo(code: code, fallback: error.message ?? "")
            )
        }
        if let exitCode = receipt.code, exitCode != 0 {
            if let refused = parseStdoutRefusal(receipt.stdout) {
                throw DomainError.serverRefused(
                    code: refused.code,
                    message: AfCompositionStartGate.refusalMessageKo(code: refused.code, fallback: refused.message)
                )
            }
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
        return AfStartOutcome(ok: true, runId: receipt.runId ?? receipt.run, message: nil)
    }

    private static func parseStdoutRefusal(_ stdout: String?) -> (code: String, message: String)? {
        guard let stdout else { return nil }
        let trimmed = stdout.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        for line in trimmed.split(whereSeparator: \.isNewline).reversed() {
            let slice = line.trimmingCharacters(in: .whitespacesAndNewlines)
            guard slice.hasPrefix("{"), let data = slice.data(using: .utf8),
                  let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let refused = obj["refused"] as? String,
                  !refused.isEmpty else {
                continue
            }
            let message = (obj["message"] as? String) ?? ""
            return (refused, message)
        }
        return nil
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
    let selector: String?
    let label: String?
    let name: String?
    let summary: String?
    let source: String?
    let readOnly: Bool?
    let version: UInt64?
    let valid: Bool?
    let yaml: String?
    let sha256: String?
    let relPath: String?
    let path: String?
    let hasActiveRun: Bool?
    let pinned: Bool?
    let selectable: Bool?
    let blockedReason: String?
    let teamPinConflict: TeamPinConflictDTO?

    package var domain: AfCompositionItem {
        AfCompositionItem(
            id: id,
            selector: selector,
            label: label,
            name: name,
            summary: summary,
            source: source,
            readOnly: readOnly,
            version: version,
            valid: valid ?? true,
            yaml: yaml,
            sha256: sha256,
            relPath: relPath,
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
    let digest: String?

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
            valid: ok ?? valid ?? fallbackErrors.isEmpty,
            errors: fallbackErrors,
            digest: digest
        )
    }
}

package struct CompositionSaveResponseDTO: Decodable, Sendable {
    let id: String?
    let selector: String?
    let relPath: String?
    let sha256: String?
    let check: CompositionCheckResponseDTO?

    package func domain(fallbackId: String) -> AfCompositionSaveOutcome {
        let resolvedId = id ?? fallbackId
        let resolvedRelPath = relPath ?? ".agent-flow/compositions/\(resolvedId).yaml"
        return AfCompositionSaveOutcome(
            id: resolvedId,
            selector: selector ?? resolvedRelPath,
            relPath: resolvedRelPath,
            sha256: sha256 ?? "",
            check: check?.domain
        )
    }
}

struct GitHubIssueWireDTO: Decodable, Sendable {
    let number: Int?
    let url: String?
    let title: String?

    var domain: SessionGitHubIssueSummary? {
        guard let number, number > 0 else { return nil }
        return SessionGitHubIssueSummary(number: number, url: url, title: title)
    }
}

struct GitHubPrWireDTO: Decodable, Sendable {
    let projectId: String?
    let number: Int?
    let title: String?
    let state: String?
    let url: String?
    let headBranch: String?
    let baseBranch: String?
    let headSha: String?
    let mergeable: String?
    let sessionId: String?

    func domain(fallbackProjectId: String) -> GitHubPrSummary? {
        guard let number, number > 0 else { return nil }
        return GitHubPrSummary(
            projectId: projectId ?? fallbackProjectId,
            number: number,
            title: title ?? "PR #\(number)",
            state: state ?? "unknown",
            url: url,
            headBranch: headBranch,
            baseBranch: baseBranch,
            headSha: headSha,
            mergeable: mergeable,
            sessionId: sessionId
        )
    }
}

package struct SessionGitHubLinksEnvelopeDTO: Decodable, Sendable {
    let pr: GitHubPrWireDTO?
    let issue: GitHubIssueWireDTO?

    package func domain(fallbackProjectId: String) -> SessionGitHubLinks {
        SessionGitHubLinks(
            linkedPr: pr?.domain(fallbackProjectId: fallbackProjectId),
            linkedIssue: issue?.domain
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

    package func fetchSessionGitHubLinks(
        sessionId: String,
        projectId: String
    ) async throws -> SessionGitHubLinks {
        try await execute { context in
            let encodedId = try segment(sessionId)
            let envelope: SessionGitHubLinksEnvelopeDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedId)/github",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return envelope.domain(fallbackProjectId: projectId)
        }
    }

    package func fetchProjectGitHubPrs(projectId: String) async throws -> [GitHubPrSummary] {
        try await execute { context in
            struct Envelope: Decodable, Sendable {
                let prs: [GitHubPrWireDTO]?
            }
            let encodedProject = try segment(projectId)
            let envelope: Envelope = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/projects/\(encodedProject)/github/prs",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return (envelope.prs ?? []).compactMap { $0.domain(fallbackProjectId: projectId) }
        }
    }

    package func fetchPrDiff(prNumber: Int, projectId: String) async throws -> GitHubPrDiff {
        try await execute { context in
            struct FileDTO: Decodable, Sendable {
                let filename: String?
                let path: String?
                let status: String?
                let additions: Int?
                let deletions: Int?
                let patch: String?
            }
            struct Envelope: Decodable, Sendable {
                let headSha: String?
                let changedFiles: Int?
                let files: [FileDTO]?
            }
            let envelope: Envelope = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/prs/\(prNumber)/diff",
                queryItems: [URLQueryItem(name: "projectId", value: projectId)],
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            let mapped = (envelope.files ?? []).compactMap { file -> GitHubPrDiffFile? in
                guard let path = file.path ?? file.filename, !path.isEmpty else { return nil }
                return GitHubPrDiffFile(
                    path: path,
                    status: file.status,
                    additions: file.additions ?? 0,
                    deletions: file.deletions ?? 0,
                    patch: file.patch
                )
            }
            return GitHubPrDiff(
                headSha: envelope.headSha,
                changedFiles: envelope.changedFiles ?? mapped.count,
                files: mapped
            )
        }
    }

    package func mergePr(
        prNumber: Int,
        projectId: String,
        method: String = "squash",
        sha: String
    ) async throws -> GitHubPrMergeOutcome {
        try await execute(write: true) { context in
            struct Body: Encodable, Sendable {
                let projectId: String
                let method: String
                let sha: String
            }
            struct Receipt: Decodable, Sendable {
                let ok: Bool?
                let merged: Bool?
                let sha: String?
            }
            let receipt: Receipt = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/prs/\(prNumber)/merge",
                body: Body(projectId: projectId, method: method, sha: sha),
                bearerToken: context.token
            )
            guard receipt.merged == true || receipt.ok == true else {
                throw DomainError.serverRefused(code: "github_merge_conflict", message: "PR 병합을 확인하지 못했습니다.")
            }
            return GitHubPrMergeOutcome(ok: receipt.ok ?? true, merged: receipt.merged ?? true, sha: receipt.sha)
        }
    }
}
