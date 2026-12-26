import AgentFlowDomain
import Foundation

public struct HostStatusResponseDTO: Decodable, Sendable {
    public let mode: String
    public let headlessHost: Bool
    public let canResume: Bool
    public let instanceId: String
    public let desktopConnected: Bool?
    public let qaNodeOnline: Bool?
    public let activeRunCount: Int?
    public let hostResources: HostResourcesSnapshotDTO?
    public let servers: [HostLocalServerDTO]?
}

public struct HostResumeResponseDTO: Decodable, Sendable {
    public let ok: Bool
    public let mode: String
    public let restarting: Bool
}

public struct QaArtifactDTO: Decodable, Sendable {
    public let artifactId: String
    public let kind: String
    public let relPath: String
    public let sha256: String
    public let bytes: Int
}

public struct QaTestResultDTO: Decodable, Sendable {
    public let id: String
    public let status: String
    public let message: String?
    public let durationMs: Int?
}

public struct QaJobResultDTO: Decodable, Sendable {
    public let status: String
    public let code: String?
    public let builtCommitSha: String
    public let artifactSha256: String?
    public let installedSha256: String?
    public let appQaRunId: String?
    public let deviceId: String?
    public let deviceName: String?
    public let osVersion: String?
    public let requiredTestIds: [String]
    public let tests: [QaTestResultDTO]
    public let failedStep: String?
    public let resultSha256: String
    public let isAfRunDone: Bool
}

public struct QaBindingChainDTO: Decodable, Sendable {
    public let approvedSha: String?
    public let checkoutSha: String?
    public let builtSha: String?
    public let installedSha: String?
    public let runId: String?
    public let matched: Bool?
}

public struct QaAttemptDTO: Decodable, Sendable {
    public let requestId: String
    public let platform: String
    public let attempt: Int
    public let state: String
    public let cause: String
    public let cancelRequestedAt: FlexibleTimestamp?
    public let result: QaJobResultDTO?
    public let artifacts: [QaArtifactDTO]?
    public let reasonCode: String?
    public let bindingChain: QaBindingChainDTO?
    public let isAfRunDone: Bool
}

public struct QaRequestDTO: Decodable, Sendable {
    public let requestId: String
    public let projectId: String
    public let afRun: String
    public let cardKey: String
    public let afRequestId: String?
    public let commitSha: String
    public let suiteId: String
    public let suiteVersion: String
    public let requiredPlatforms: [String]
    public let payloadSha256: String
    public let state: String
    public let approvedBy: String?
    public let approvedAt: FlexibleTimestamp?
    public let attempts: [QaAttemptDTO]?
    public let participants: [String]?
    public let requestedByBotId: String?
    public let botNote: String?
    public let discardedAt: String?
    public let nodeOnline: Bool?
    public let isAfRunDone: Bool
}

public struct QaRequestListResponseDTO: Decodable, Sendable {
    public let requests: [QaRequestDTO]
}

public struct QaNodeSimulatorDTO: Decodable, Sendable {
    public let name: String
    public let platform: String
    public let udidOrAvd: String?
    public let state: String?
}

public struct QaNodeDTO: Decodable, Sendable {
    public let nodeId: String
    public let sessionId: String?
    public let label: String?
    public let platforms: [String]?
    public let projectIds: [String]?
    public let state: String?
    public let online: Bool?
    public let simulators: [QaNodeSimulatorDTO]?
}

public struct QaNodesListResponseDTO: Decodable, Sendable {
    public let nodes: [QaNodeDTO]?
    public let anyOnline: Bool?
}

public struct ApproveQaRequestBodyDTO: Encodable, Sendable {
    public let expectedPayloadSha256: String

    public init(expectedPayloadSha256: String) {
        self.expectedPayloadSha256 = expectedPayloadSha256
    }
}

enum QaDtoMapper {
    static func mapHostStatus(_ dto: HostStatusResponseDTO) throws -> HostStatus {
        guard let mode = HostMode(rawValue: dto.mode) else {
            throw DomainError.networkFailure("알 수 없는 호스트 모드입니다: \(dto.mode)")
        }
        return HostStatus(
            mode: mode,
            headlessHost: dto.headlessHost,
            canResume: dto.canResume,
            instanceId: dto.instanceId,
            desktopConnected: dto.desktopConnected,
            qaNodeOnline: dto.qaNodeOnline,
            activeRunCount: dto.activeRunCount,
            hostResources: dto.hostResources.map(HostResourcesDtoMapper.mapSnapshot),
            servers: dto.servers.map { $0.map(HostResourcesDtoMapper.mapServer) }
        )
    }

    static func mapHostResume(_ dto: HostResumeResponseDTO) throws -> HostResumeResponse {
        guard let mode = HostMode(rawValue: dto.mode) else {
            throw DomainError.networkFailure("알 수 없는 호스트 모드입니다: \(dto.mode)")
        }
        return HostResumeResponse(ok: dto.ok, mode: mode, restarting: dto.restarting)
    }

    static func mapRequest(_ dto: QaRequestDTO) throws -> QaRequest {
        guard dto.isAfRunDone == false else {
            throw DomainError.networkFailure("QA 응답은 완료 판정을 대체할 수 없습니다.")
        }
        guard let state = QaRequestState(rawValue: dto.state) else {
            throw DomainError.networkFailure("알 수 없는 QA 요청 상태입니다: \(dto.state)")
        }
        let platforms = try dto.requiredPlatforms.map { raw -> QaPlatform in
            guard let platform = QaPlatform(rawValue: raw) else {
                throw DomainError.networkFailure("알 수 없는 QA 플랫폼입니다: \(raw)")
            }
            return platform
        }
        let attempts = try (dto.attempts ?? []).map(mapAttempt)
        return QaRequest(
            requestId: dto.requestId,
            projectId: dto.projectId,
            afRun: dto.afRun,
            cardKey: dto.cardKey,
            afRequestId: dto.afRequestId,
            commitSha: dto.commitSha,
            suiteId: dto.suiteId,
            suiteVersion: dto.suiteVersion,
            requiredPlatforms: platforms,
            payloadSha256: dto.payloadSha256,
            state: state,
            approvedBy: dto.approvedBy,
            approvedAt: dto.approvedAt?.date,
            attempts: attempts,
            participants: dto.participants,
            requestedByBotId: dto.requestedByBotId,
            botNote: dto.botNote,
            discardedAt: dto.discardedAt,
            nodeOnline: dto.nodeOnline
        )
    }

    static func mapAttempt(_ dto: QaAttemptDTO) throws -> QaAttempt {
        guard dto.isAfRunDone == false else {
            throw DomainError.networkFailure("QA 시도는 완료 판정을 대체할 수 없습니다.")
        }
        guard let platform = QaPlatform(rawValue: dto.platform) else {
            throw DomainError.networkFailure("알 수 없는 QA 플랫폼입니다: \(dto.platform)")
        }
        guard let state = QaJobState(rawValue: dto.state) else {
            throw DomainError.networkFailure("알 수 없는 QA 작업 상태입니다: \(dto.state)")
        }
        let cause = QaJobCause(rawValue: dto.cause) ?? .initial
        let mappedResult = try dto.result.map(mapResult)
        let artifacts = (dto.artifacts ?? []).map {
            QaArtifact(
                artifactId: $0.artifactId,
                kind: $0.kind,
                relPath: $0.relPath,
                sha256: $0.sha256,
                bytes: $0.bytes
            )
        }
        let chain = dto.bindingChain.map {
            QaBindingChain(
                approvedSha: $0.approvedSha,
                checkoutSha: $0.checkoutSha,
                builtSha: $0.builtSha,
                installedSha: $0.installedSha,
                runId: $0.runId,
                matched: $0.matched ?? false
            )
        }
        return QaAttempt(
            requestId: dto.requestId,
            platform: platform,
            attempt: dto.attempt,
            state: state,
            cause: cause,
            cancelRequestedAt: dto.cancelRequestedAt?.date,
            result: mappedResult,
            artifacts: artifacts,
            reasonCode: dto.reasonCode,
            bindingChain: chain
        )
    }

    static func mapResult(_ dto: QaJobResultDTO) throws -> QaJobResult {
        guard dto.isAfRunDone == false else {
            throw DomainError.networkFailure("QA 결과는 완료 판정을 대체할 수 없습니다.")
        }
        guard let status = QaVerdict(rawValue: dto.status) else {
            throw DomainError.networkFailure("알 수 없는 QA 판정입니다: \(dto.status)")
        }
        let tests = dto.tests.map { item in
            QaTestResult(
                id: item.id,
                status: QaVerdict(rawValue: item.status) ?? .blocked,
                message: item.message,
                durationMs: item.durationMs
            )
        }
        return QaJobResult(
            status: status,
            code: dto.code,
            builtCommitSha: dto.builtCommitSha,
            artifactSha256: dto.artifactSha256,
            installedSha256: dto.installedSha256,
            appQaRunId: dto.appQaRunId,
            deviceId: dto.deviceId,
            deviceName: dto.deviceName,
            osVersion: dto.osVersion,
            requiredTestIds: dto.requiredTestIds,
            tests: tests,
            failedStep: dto.failedStep,
            resultSha256: dto.resultSha256
        )
    }

    static func mapNodesSnapshot(_ dto: QaNodesListResponseDTO) -> QaNodesSnapshot {
        let mappedNodes = (dto.nodes ?? []).map { node in
            let simulators = (node.simulators ?? []).map { sim in
                QaNodeSimulator(
                    name: sim.name,
                    platform: sim.platform,
                    udidOrAvd: sim.udidOrAvd ?? "",
                    state: sim.state ?? "unknown"
                )
            }
            return QaNodeSummary(
                nodeId: node.nodeId,
                label: (node.label?.isEmpty == false ? node.label : nil) ?? node.nodeId,
                platforms: node.platforms ?? [],
                projectIds: node.projectIds ?? [],
                state: node.state ?? "active",
                online: node.online ?? false,
                simulators: simulators
            )
        }
        let anyOnline = dto.anyOnline ?? mappedNodes.contains(where: \.online)
        return QaNodesSnapshot(nodes: mappedNodes, anyOnline: anyOnline)
    }
}
