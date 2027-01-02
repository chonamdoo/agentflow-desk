import Foundation

public extension DomainError {
    static let approvalAccessCodes: Set<String> = [
        "unauthorized", "sign_in_required", "forbidden", "mobile_scope_denied", "mobile_readonly", "http_401", "http_403"
    ]

    static func approvalReadRefusal(status: Int, code: String?, message: String?) -> DomainError? {
        guard status == 403 || status == 401 else { return nil }
        let detail = message ?? "Server returned status \(status)"
        guard let code, !code.isEmpty else { return .serverRefused(code: "http_\(status)", message: detail) }
        return .serverRefused(code: approvalAccessCodes.contains(code) ? code : "http_\(status)", message: detail)
    }

    var revokesApprovalAccess: Bool {
        switch self {
        case .unauthorized, .noActiveProfile, .networkFailure("HTTP 401"), .networkFailure("HTTP 403"):
            return true
        case .serverRefused(let code, _):
            return Self.approvalAccessCodes.contains(code)
        default:
            return false
        }
    }
}

public enum DomainError: Error, LocalizedError, Sendable, Equatable {
    public static let keychainInteractionNotAllowedStatus: Int32 = -25308

    case noActiveProfile
    case keychainLocked(Int32)
    case biometricRequired
    case biometricFailed(String)
    case actionForbiddenOnMobile(MobileCapabilityAction)
    case approvalExpired(String)
    case serverRefused(code: String, message: String)
    case networkFailure(String)
    case transportFailure(TransportFailureKind, String)
    case unauthorized
    case invalidInput(String)

    public var errorDescription: String? { userFacingMessageKo }

    public var userFacingMessageKo: String {
        switch self {
        case .noActiveProfile:
            return "연결된 Nara 호스트가 없습니다."
        case .keychainLocked(let status):
            if status == Self.keychainInteractionNotAllowedStatus {
                return "기기 잠금을 해제한 뒤 다시 시도해 주세요."
            }
            return "보안 저장소(Keychain)에 접근하지 못했습니다. 앱 서명 또는 기기 설정을 확인해 주세요."
        case .biometricRequired:
            return "이 작업은 Face ID 확인이 필요합니다."
        case .biometricFailed(let reason):
            return UserFacingCopy.sanitizeRawMessageKo(reason, defaultMessage: "Face ID 확인을 완료하지 못했습니다.")
        case .actionForbiddenOnMobile:
            return "이 기기에서는 이 작업을 할 수 없습니다."
        case .approvalExpired:
            return "확인 유효 시간이 지나 처리할 수 없습니다."
        case .serverRefused(let code, let message):
            if let accountMessage = ProviderAccountErrorClassifier.messageKo(statusCode: nil, code: code) {
                return accountMessage
            }
            return UserFacingCopy.refusalMessageKo(code: code, fallback: message)
        case .networkFailure(let message):
            return UserFacingCopy.sanitizeRawMessageKo(message, defaultMessage: "네트워크 오류로 요청을 처리하지 못했습니다.")
        case .transportFailure(let kind, _):
            return UserFacingCopy.transportErrorMessageKo(kind)
        case .unauthorized:
            return "인증이 필요합니다. 기기를 다시 연결해 주세요."
        case .invalidInput(let message):
            return UserFacingCopy.sanitizeRawMessageKo(message, defaultMessage: "입력 내용을 확인해 주세요.")
        }
    }
}

public struct SessionAccessDeniedError: Error, LocalizedError, Sendable, Equatable {
    public let statusCode: Int
    public let code: String?
    public let message: String

    public init(statusCode: Int, code: String?, message: String) {
        self.statusCode = statusCode
        self.code = code
        self.message = message
    }

    public var errorDescription: String? {
        "이 휴대폰에서 볼 수 없거나 없어진 대화예요"
    }

    public static func classify(statusCode: Int?, code: String?) -> SessionAccessState? {
        let normalizedCode = code?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let authLossCodes: Set<String> = [
            "mobile_readonly",
            "readonly_forbidden",
            "forbidden_origin",
            "token_revoked",
            "unauthorized",
            "sign_in_required",
            "http_401"
        ]
        if let normalizedCode, authLossCodes.contains(normalizedCode) {
            return nil
        }
        if statusCode == 403 || statusCode == 404 {
            return .unavailable(statusCode: statusCode, code: normalizedCode)
        }
        switch normalizedCode {
        case "project_forbidden", "session_not_found", "project_not_found", "forbidden", "http_403", "http_404":
            return .unavailable(statusCode: statusCode, code: normalizedCode)
        default:
            return nil
        }
    }
}

public protocol ComposerModelRepository: Sendable {
    func fetchComposerModels(for target: ComposerModelTarget) async throws -> [ComposerModel]
    func fetchComposerModelCatalog(for target: ComposerModelTarget) async throws -> ComposerModelCatalog
    func fetchModelPreferences() async throws -> ModelPreferences
}

public extension ComposerModelRepository {
    func fetchComposerModelCatalog(for target: ComposerModelTarget) async throws -> ComposerModelCatalog {
        ComposerModelCatalog(models: try await fetchComposerModels(for: target), omitted: nil)
    }

    func fetchModelPreferences() async throws -> ModelPreferences {
        .empty
    }
}

public protocol BotRepository: Sendable {
    func fetchBots() async throws -> [BotSummary]
    func fetchRooms() async throws -> [RoomSummary]
    func fetchDeliverables(botId: String) async throws -> [DeliverableReceipt]
    func fetchRunDiff(runId: String) async throws -> [DiffFile]
    func sendBotPrompt(
        botId: String,
        prompt: String,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft]
    ) async throws -> String?
    func sendBotPrompt(botId: String, prompt: String, model: ComposerModel?) async throws -> String?
    func sendBotChatMessage(
        botId: String,
        prompt: String,
        conversationId: String?,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft]
    ) async throws -> BotChatSendResult
    func sendBotChatMessage(
        botId: String,
        prompt: String,
        conversationId: String?,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft],
        deepDrill: Bool?
    ) async throws -> BotChatSendResult
    func sendBotChatMessage(
        botId: String,
        prompt: String,
        conversationId: String?,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft],
        deepDrill: Bool?,
        materialRef: MaterialRef?
    ) async throws -> BotChatSendResult
    func fetchBotResultChecklist(botId: String, blockId: String) async throws -> BotResultChecklistSnapshot
    func toggleBotResultChecklistItem(
        botId: String,
        blockId: String,
        itemId: String,
        checked: Bool,
        conversationId: String?
    ) async throws -> BotResultChecklistSnapshot
    /// Submits a bot-drawn form. The server answers with the pending approval it created.
    func submitGenUi(botId: String, blockId: String, values: [String: String]) async throws -> GenUiSubmission
    func submitGenUi(
        host: RemoteHostProfile, botId: String, blockId: String, values: [String: String]
    ) async throws -> GenUiSubmission
    func fetchMcpInstalls() async throws -> [McpInstallSummary]
    func toggleBotMcpInstall(installId: String, botId: String, enabled: Bool) async throws -> McpInstallSummary
    func fetchBotDetail(botId: String) async throws -> BotDetailSnapshot
    func fetchBrowserScreenshot(botId: String, artifactId: String) async throws -> Data
    func resolveBrowserWall(botId: String, action: String, runId: String?) async throws
    func toggleBotState(botId: String, active: Bool) async throws -> BotSummary
    func toggleBotRoutine(botId: String, routineId: String, paused: Bool) async throws -> BotRoutineSummary
    func fetchScheduleCalendar(tzOffsetMinutes: Int) async throws -> ScheduleCalendarSnapshot
    func fetchScheduleCalendar(tzOffsetMinutes: Int, startMs: Int64?, endMs: Int64?) async throws -> ScheduleCalendarSnapshot
    func parseNaturalLanguageSchedule(text: String, tzOffsetMinutes: Int) async throws -> ParsedScheduleDraft
    func previewScheduleNextRuns(_ request: SchedulePreviewRequest) async throws -> SchedulePreviewResponse
    func createBotRoutine(botId: String, spec: RoutineWriteSpec) async throws -> BotRoutineSummary
    func updateBotRoutine(botId: String, routineId: String, spec: RoutineWriteSpec) async throws -> BotRoutineSummary
    func deleteBotRoutine(botId: String, routineId: String) async throws
    func runBotRoutineNow(botId: String, routineId: String) async throws -> String
    func fetchWorkflowRuns(botId: String?) async throws -> [WorkflowRunSummary]
    func fetchWorkflowHandoffs(runId: String) async throws -> [WorkflowHandoffSummary]
    func completeWorkflowHandoff(
        runId: String,
        handoffId: String,
        decision: ApprovalResolution,
        reason: String?
    ) async throws -> WorkflowRunSummary
    func fetchBotTemplates(botId: String?) async throws -> BotTemplatesCatalog
    func fetchConnectors() async throws -> [ConnectorHealthSummary]
    func fetchResumableSessions() async throws -> [ResumableSessionSummary]
    func resumeSessionRecovery(sessionId: String) async throws -> ResumeRecoveryOutcome
    func fetchMcpPreview(projectId: String?, botId: String?) async throws -> [McpPreviewServer]
    func fetchBotIntegrations(botId: String) async throws -> [BotIntegrationItem]
    func fetchBotAutomations(botId: String, limit: Int?) async throws -> [BotAutomationSummary]
    func fetchBotMessages(botId: String, conversationId: String?) async throws -> BotChatThread
    func stopBotConversation(botId: String, conversationId: String) async throws
    func deleteBot(botId: String) async throws
    func fetchRoomDetail(roomId: String) async throws -> RoomSummary
    func fetchRoomMessagesPage(roomId: String, beforeSeq: String?, limit: Int) async throws -> RoomMessagesPage?
    func createRoom(
        name: String,
        mode: String,
        botIds: [String],
        maxHops: Int?,
        coordinatorBotId: String?,
        starterPrompt: String?
    ) async throws -> RoomSummary
    func updateRoom(
        roomId: String,
        name: String?,
        botIds: [String]?,
        mode: String?,
        maxHops: Int?,
        coordinatorBotId: String?
    ) async throws -> RoomSummary
    func updateRoom(
        roomId: String,
        name: String?,
        botIds: [String]?,
        mode: String?,
        maxHops: Int?,
        coordinatorBotId: String?,
        turnSeq: Int?
    ) async throws -> RoomSummary
    func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft]
    ) async throws -> RoomSummary
    func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft],
        sendMode: RoomSendMode?,
        resume: Bool
    ) async throws -> RoomSummary
    func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft],
        sendMode: RoomSendMode?,
        resume: Bool,
        deepDrill: Bool?
    ) async throws -> RoomSummary
    func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft],
        sendMode: RoomSendMode?,
        resume: Bool,
        deepDrill: Bool?,
        replyTarget: RoomReplyTarget?
    ) async throws -> RoomSummary
    func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft],
        sendMode: RoomSendMode?,
        resume: Bool,
        deepDrill: Bool?,
        replyTarget: RoomReplyTarget?,
        materialRef: MaterialRef?
    ) async throws -> RoomSummary
    func stopRoom(roomId: String) async throws -> RoomSummary
    func stopRoom(roomId: String, botId: String?) async throws -> RoomSummary
    func commitRoomCard(
        roomId: String,
        cardId: String,
        actionKind: RoomCardActionKind,
        optionId: String?,
        params: [String: String]?
    ) async throws -> RoomCardCommitResult
}

public extension BotRepository {
    func submitGenUi(
        host: RemoteHostProfile, botId: String, blockId: String, values: [String: String]
    ) async throws -> GenUiSubmission {
        throw DomainError.noActiveProfile
    }

    func sendBotChatMessage(
        botId: String,
        prompt: String,
        conversationId: String?,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft],
        deepDrill: Bool?
    ) async throws -> BotChatSendResult {
        try await sendBotChatMessage(
            botId: botId,
            prompt: prompt,
            conversationId: conversationId,
            model: model,
            attachments: attachments
        )
    }

    func sendBotChatMessage(
        botId: String,
        prompt: String,
        conversationId: String?,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft],
        deepDrill: Bool?,
        materialRef: MaterialRef?
    ) async throws -> BotChatSendResult {
        try await sendBotChatMessage(
            botId: botId,
            prompt: prompt,
            conversationId: conversationId,
            model: model,
            attachments: attachments,
            deepDrill: deepDrill
        )
    }

    func stopBotConversation(
        botId: String,
        conversationId: String
    ) async throws {
        throw DomainError.serverRefused(
            code: "conversation_stop_unavailable",
            message: "이 대화의 답변을 멈출 수 없습니다."
        )
    }

    func fetchBotResultChecklist(botId: String, blockId: String) async throws -> BotResultChecklistSnapshot {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: BotResultChecklistRefusalKind.capabilityUnavailable.userFacingMessageKo
        )
    }

    func toggleBotResultChecklistItem(
        botId: String,
        blockId: String,
        itemId: String,
        checked: Bool,
        conversationId: String?
    ) async throws -> BotResultChecklistSnapshot {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: BotResultChecklistRefusalKind.capabilityUnavailable.userFacingMessageKo
        )
    }

    func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft],
        sendMode: RoomSendMode?,
        resume: Bool,
        deepDrill: Bool?
    ) async throws -> RoomSummary {
        try await sendRoomMessage(
            roomId: roomId,
            content: content,
            turnSeq: turnSeq,
            targetBotId: targetBotId,
            attachments: attachments,
            sendMode: sendMode,
            resume: resume
        )
    }

    func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft],
        sendMode: RoomSendMode?,
        resume: Bool,
        deepDrill: Bool?,
        replyTarget: RoomReplyTarget?
    ) async throws -> RoomSummary {
        try await sendRoomMessage(
            roomId: roomId,
            content: content,
            turnSeq: turnSeq,
            targetBotId: targetBotId,
            attachments: attachments,
            sendMode: sendMode,
            resume: resume,
            deepDrill: deepDrill
        )
    }

    func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft],
        sendMode: RoomSendMode?,
        resume: Bool,
        deepDrill: Bool?,
        replyTarget: RoomReplyTarget?,
        materialRef: MaterialRef?
    ) async throws -> RoomSummary {
        try await sendRoomMessage(
            roomId: roomId,
            content: content,
            turnSeq: turnSeq,
            targetBotId: targetBotId,
            attachments: attachments,
            sendMode: sendMode,
            resume: resume,
            deepDrill: deepDrill,
            replyTarget: replyTarget
        )
    }

    func sendBotPrompt(
        botId: String,
        prompt: String,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft]
    ) async throws -> String? {
        try await sendBotPrompt(botId: botId, prompt: prompt, model: model)
    }

    func sendBotChatMessage(
        botId: String,
        prompt: String,
        conversationId: String?,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft]
    ) async throws -> BotChatSendResult {
        let runId = try await sendBotPrompt(botId: botId, prompt: prompt, model: model, attachments: attachments)
        return BotChatSendResult(conversationId: conversationId, linkedRunId: runId)
    }

    func fetchMcpInstalls() async throws -> [McpInstallSummary] {
        []
    }

    func toggleBotMcpInstall(installId: String, botId: String, enabled: Bool) async throws -> McpInstallSummary {
        throw DomainError.serverRefused(code: "mobile_forbidden", message: "읽기 전용 세션에서는 MCP 연결을 바꿀 수 없습니다.")
    }

    func fetchBotDetail(botId: String) async throws -> BotDetailSnapshot {
        BotDetailSnapshot(deliverables: try await fetchDeliverables(botId: botId))
    }

    func fetchBrowserScreenshot(botId: String, artifactId: String) async throws -> Data {
        throw DomainError.networkFailure("브라우저 화면을 불러올 수 없습니다.")
    }

    func resolveBrowserWall(botId: String, action: String, runId: String?) async throws {}

    func toggleBotState(botId: String, active: Bool) async throws -> BotSummary {
        throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 봇 상태를 바꿀 수 없습니다.")
    }

    func toggleBotRoutine(botId: String, routineId: String, paused: Bool) async throws -> BotRoutineSummary {
        throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 스케줄을 바꿀 수 없습니다.")
    }

    func fetchScheduleCalendar(tzOffsetMinutes: Int) async throws -> ScheduleCalendarSnapshot {
        ScheduleCalendarSnapshot(timezone: "Asia/Seoul", routines: [], upcoming: [])
    }

    func fetchScheduleCalendar(tzOffsetMinutes: Int, startMs: Int64?, endMs: Int64?) async throws -> ScheduleCalendarSnapshot {
        try await fetchScheduleCalendar(tzOffsetMinutes: tzOffsetMinutes)
    }

    func parseNaturalLanguageSchedule(text: String, tzOffsetMinutes: Int) async throws -> ParsedScheduleDraft {
        throw DomainError.serverRefused(code: "not_supported", message: "스케줄 해석 기능을 지원하지 않습니다.")
    }

    func previewScheduleNextRuns(_ request: SchedulePreviewRequest) async throws -> SchedulePreviewResponse {
        throw DomainError.serverRefused(code: "preview_unsupported", message: "연결된 서버가 다음 3회 미리보기를 아직 지원하지 않습니다.")
    }

    func createBotRoutine(botId: String, spec: RoutineWriteSpec) async throws -> BotRoutineSummary {
        throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 스케줄을 만들 수 없습니다.")
    }

    func updateBotRoutine(botId: String, routineId: String, spec: RoutineWriteSpec) async throws -> BotRoutineSummary {
        throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 스케줄을 수정할 수 없습니다.")
    }

    func deleteBotRoutine(botId: String, routineId: String) async throws {
        throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 스케줄을 삭제할 수 없습니다.")
    }

    func runBotRoutineNow(botId: String, routineId: String) async throws -> String {
        throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 스케줄을 실행할 수 없습니다.")
    }

    func fetchWorkflowRuns(botId: String?) async throws -> [WorkflowRunSummary] {
        []
    }

    func fetchWorkflowHandoffs(runId: String) async throws -> [WorkflowHandoffSummary] {
        []
    }

    func completeWorkflowHandoff(
        runId: String,
        handoffId: String,
        decision: ApprovalResolution,
        reason: String?
    ) async throws -> WorkflowRunSummary {
        throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 승인하거나 거절할 수 없습니다.")
    }

    func fetchBotTemplates(botId: String?) async throws -> BotTemplatesCatalog {
        BotTemplatesCatalog()
    }

    func fetchConnectors() async throws -> [ConnectorHealthSummary] {
        []
    }

    func fetchResumableSessions() async throws -> [ResumableSessionSummary] {
        []
    }

    func resumeSessionRecovery(sessionId: String) async throws -> ResumeRecoveryOutcome {
        throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 세션을 재개할 수 없습니다.")
    }

    func fetchMcpPreview(projectId: String?, botId: String?) async throws -> [McpPreviewServer] {
        []
    }

    func fetchBotIntegrations(botId: String) async throws -> [BotIntegrationItem] {
        []
    }

    func fetchBotAutomations(botId: String, limit: Int?) async throws -> [BotAutomationSummary] {
        []
    }

    func fetchBotMessages(botId: String, conversationId: String?) async throws -> BotChatThread {
        BotChatThread()
    }

    func deleteBot(botId: String) async throws {
        throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 봇을 삭제할 수 없습니다.")
    }

    func fetchRoomDetail(roomId: String) async throws -> RoomSummary {
        throw DomainError.networkFailure("그룹 대화 정보를 불러올 수 없습니다.")
    }

    func fetchRoomMessagesPage(roomId: String, beforeSeq: String?, limit: Int) async throws -> RoomMessagesPage? {
        nil
    }

    func createRoom(
        name: String,
        mode: String,
        botIds: [String],
        maxHops: Int?,
        coordinatorBotId: String?,
        starterPrompt: String?
    ) async throws -> RoomSummary {
        throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 그룹 대화를 만들 수 없습니다.")
    }

    func updateRoom(
        roomId: String,
        name: String?,
        botIds: [String]?,
        mode: String?,
        maxHops: Int?,
        coordinatorBotId: String?
    ) async throws -> RoomSummary {
        throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 그룹 대화를 수정할 수 없습니다.")
    }

    func updateRoom(
        roomId: String,
        name: String?,
        botIds: [String]?,
        mode: String?,
        maxHops: Int?,
        coordinatorBotId: String?,
        turnSeq: Int?
    ) async throws -> RoomSummary {
        try await updateRoom(
            roomId: roomId,
            name: name,
            botIds: botIds,
            mode: mode,
            maxHops: maxHops,
            coordinatorBotId: coordinatorBotId
        )
    }

    func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?
    ) async throws -> RoomSummary {
        try await sendRoomMessage(
            roomId: roomId,
            content: content,
            turnSeq: turnSeq,
            targetBotId: targetBotId,
            attachments: []
        )
    }

    func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft]
    ) async throws -> RoomSummary {
        throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 그룹 대화에 메시지를 보낼 수 없습니다.")
    }

    func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft],
        sendMode: RoomSendMode?,
        resume: Bool
    ) async throws -> RoomSummary {
        if sendMode != nil || resume {
            throw DomainError.invalidInput("진행 중 전송 방식 또는 재개 기능을 지원하지 않는 저장소입니다.")
        }
        return try await sendRoomMessage(
            roomId: roomId,
            content: content,
            turnSeq: turnSeq,
            targetBotId: targetBotId,
            attachments: attachments
        )
    }

    func stopRoom(roomId: String) async throws -> RoomSummary {
        throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 그룹 대화를 멈출 수 없습니다.")
    }

    func stopRoom(roomId: String, botId: String?) async throws -> RoomSummary {
        if let clean = botId?.trimmingCharacters(in: .whitespacesAndNewlines), !clean.isEmpty {
            throw DomainError.invalidInput("개별 봇 중단 기능을 지원하지 않는 저장소입니다.")
        }
        return try await stopRoom(roomId: roomId)
    }

    func commitRoomCard(
        roomId: String,
        cardId: String,
        actionKind: RoomCardActionKind,
        optionId: String?,
        params: [String: String]?
    ) async throws -> RoomCardCommitResult {
        throw DomainError.invalidInput("카드 작업을 지원하지 않는 저장소입니다.")
    }
}

/// Streams live room events (`room.message`, `room.updated`, `room.completed`, `room.halted`, `room.progress`)
/// for a specific room over the Desk realtime WebSocket.
public enum DeskSessionEvent: Sendable, Equatable {
    case progress(sessionId: String, turnId: String? = nil, label: String?)
    case terminal(sessionId: String, turnId: String? = nil)
    case resync(sessionId: String)
    case changed(sessionId: String)
    case schedulesUpdated(sessionId: String)
    case deleted(sessionId: String)
    case subagentUpdated(sessionId: String, subagent: SessionObservedSubagent)
    case followupsUpdated(sessionId: String, followups: SessionFollowups?)
    case autonomyUpdated(sessionId: String, autonomy: SessionAutonomy)
    case pinnedUpdated(sessionId: String, pinnedAt: String?)
    case failover(sessionId: String, event: ProviderFailoverNotification)
    case secretRequestUpdated(SecretRequestUpdate)
    case disconnected(sessionId: String)
}

public enum DeskWorkspaceRealtimeEvent: Sendable, Equatable {
    case workflow(botId: String?)
    case schedule(botId: String?)
    case automation(botId: String?)
    case botMemory(botId: String?)
    case botDashboard(botId: String?)
    case connector
    case channelTicket
    case personalAction
    case toolApproval(sessionId: String?)
    case sessionLifecycle(projectId: String?, sessionId: String?, deleted: Bool)
    case projectUpdated(projectId: String?)
    case settingsUpdated
    case providersUpdated
    case estopUpdated
    case resync
}

public protocol RoomRealtimeClient: Sendable {
    func streamRoomEvents(roomId: String) -> AsyncStream<DeskRoomEvent>
    func streamSessionEvents(sessionId: String) -> AsyncStream<DeskSessionEvent>
    func streamAccountFailoverEvents() -> AsyncStream<DeskFailoverRealtimeEvent>
    func streamInboxEvents() -> AsyncStream<Void>
    func streamWorkspaceEvents() -> AsyncStream<DeskWorkspaceRealtimeEvent>
    func streamHostResourcesEvents() -> AsyncStream<HostResourcesRealtimeEvent>
    func streamWorkTasksEvents(sessionId: String?) -> AsyncStream<PmWorkTasksStreamEvent>
    func streamSessionAgentsEvents(sessionId: String?) -> AsyncStream<SessionAgentsStreamEvent>
}

public extension RoomRealtimeClient {
    func streamSessionEvents(sessionId: String) -> AsyncStream<DeskSessionEvent> {
        AsyncStream { continuation in
            continuation.finish()
        }
    }

    func streamAccountFailoverEvents() -> AsyncStream<DeskFailoverRealtimeEvent> {
        AsyncStream { continuation in
            continuation.finish()
        }
    }

    func streamInboxEvents() -> AsyncStream<Void> {
        AsyncStream { continuation in
            continuation.finish()
        }
    }

    func streamWorkspaceEvents() -> AsyncStream<DeskWorkspaceRealtimeEvent> {
        AsyncStream { continuation in
            continuation.finish()
        }
    }

    func streamHostResourcesEvents() -> AsyncStream<HostResourcesRealtimeEvent> {
        AsyncStream { continuation in
            continuation.finish()
        }
    }

    func streamWorkTasksEvents(sessionId: String? = nil) -> AsyncStream<PmWorkTasksStreamEvent> {
        AsyncStream { continuation in
            continuation.finish()
        }
    }

    func streamSessionAgentsEvents(sessionId: String? = nil) -> AsyncStream<SessionAgentsStreamEvent> {
        AsyncStream { continuation in
            continuation.finish()
        }
    }
}

public protocol SessionAgentsRepository: Sendable {
    func fetchSessionAgents(
        sessionId: String,
        scope: SessionAgentsScope,
        limit: Int,
        cursor: String?
    ) async throws -> SessionAgentsPage
}

public protocol SessionContextHandoffRepository: Sendable {
    func performSessionContextHandoff(
        sessionId: String,
        request: ContextHandoffRequest
    ) async throws -> SessionContextHandoffResult
}

public protocol AccountFailoverRepository: Sendable {
    func load() async throws -> AccountFailoverSnapshot
    func patchPolicy(
        provider: ProviderId,
        autoSwitchOnLimit: Bool?,
        backupAccountIds: [String]?
    ) async throws -> [ProviderId: ProviderFailoverPolicyData]
}

public protocol AccountManagementRepository: Sendable {
    func addAccount(provider: ProviderId, alias: String?) async throws -> String
    func startLogin(accountId: String, requestId: String) async throws -> ProviderLoginAttempt
    func loginStatus(accountId: String, attemptId: String) async throws -> ProviderLoginAttempt
    func cancelLogin(accountId: String, attemptId: String) async throws
    var canRelayCallback: Bool { get }
    func relayCallback(attemptId: String, pasted: String) async throws
    func reorder(accountIds: [String]) async throws
    func probe(accountId: String) async throws
    func removalImpact(accountId: String) async throws -> AccountRemovalImpact
    func logOut(accountId: String) async throws
    func deleteAccount(accountId: String) async throws
}

public protocol InboxRepository: Sendable {
    func fetchPendingApprovals() async throws -> [ApprovalRequest]
    func fetchPendingApprovalsWithWarning() async throws -> (approvals: [ApprovalRequest], toolApprovalsWarning: String?)
    func submitApprovalDecision(
        approval: ApprovalRequest,
        decision: ApprovalResolution,
        biometricAttested: Bool,
        denialReason: String?
    ) async throws -> ApprovalOutcome
}

extension InboxRepository {
    public func fetchPendingApprovalsWithWarning() async throws -> (approvals: [ApprovalRequest], toolApprovalsWarning: String?) {
        (try await fetchPendingApprovals(), nil)
    }

    public func submitApprovalDecision(
        approval: ApprovalRequest,
        decision: ApprovalResolution,
        biometricAttested: Bool
    ) async throws -> ApprovalOutcome {
        try await submitApprovalDecision(
            approval: approval,
            decision: decision,
            biometricAttested: biometricAttested,
            denialReason: nil
        )
    }
}

public protocol ProjectRepository: Sendable {
    func fetchProjects() async throws -> [ProjectSummary]
    func fetchProjectsWithCapabilities() async throws -> (projects: [ProjectSummary], capabilities: PhaseBServerCapabilities)
    func fetchProjectsSnapshot() async throws -> (projects: [ProjectSummary], capabilities: PhaseBServerCapabilities, projectlessSessions: [ProjectSessionSummary])
    func fetchServerCapabilities() async throws -> PhaseBServerCapabilities
    func fetchProjectMaterials(projectId: String, limit: Int, query: String?) async throws -> ProjectMaterialListResult
    func fetchProjectMaterialPreview(projectId: String, materialId: String, forSend: Bool) async throws -> ProjectMaterialPreview
    func createSession(_ input: CreateSessionInput) async throws -> ProjectSessionSummary
    func fetchIssues(projectId: String) async throws -> [IssueSummary]
    func resolveOrchestratorSession() async throws -> ProjectSessionSummary
    func sendOrchestratorPrompt(_ prompt: String, model: ComposerModel?) async throws -> OrchestratorPromptReceipt
    func sendOrchestratorPrompt(
        _ prompt: String,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft]
    ) async throws -> OrchestratorPromptReceipt
    func sendOrchestratorPrompt(
        _ prompt: String,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft],
        materialRef: MaterialRef?
    ) async throws -> OrchestratorPromptReceipt
    func sendHomeProjectRequest(_ input: HomeProjectRequestInput) async throws -> HomeProjectRequestResult
    func confirmHomeProjectRequest(
        bindingId: String,
        input: ConfirmHomeProjectRequestInput
    ) async throws -> HomeProjectRequestResult
    func fetchSessionDetail(sessionId: String) async throws -> ProjectSessionDetail
    func fetchEarlierTurns(sessionId: String, beforeTurnId: String) async throws -> ProjectSessionDetail
    func compactSession(sessionId: String, focus: String?) async throws
    func sendSessionMessage(sessionId: String, text: String, model: ComposerModel?) async throws -> String
    func sendSessionMessage(
        sessionId: String,
        text: String,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft]
    ) async throws -> String
    func sendSessionMessage(
        sessionId: String,
        text: String,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft],
        materialRef: MaterialRef?
    ) async throws -> String
    func sendSessionMessage(
        sessionId: String,
        text: String,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft],
        materialRef: MaterialRef?,
        quoteRefs: [QuoteRef],
        excludeMemoryIds: [String],
        clientMessageId: String?
    ) async throws -> String
    func interruptSession(sessionId: String) async throws -> String
    func sendQueuedMessageNow(sessionId: String, messageId: String) async throws -> [QueuedSessionMessage]?
    func deleteQueuedMessage(sessionId: String, messageId: String) async throws -> [QueuedSessionMessage]?
    func respondToSessionQuestion(
        sessionId: String,
        requestId: String,
        response: SessionQuestionResponse
    ) async throws
    func stopSubagent(
        sessionId: String,
        itemId: String,
        controlId: String
    ) async throws -> SubagentStopStatus
    func createSideChat(
        sessionId: String,
        turnId: String?,
        question: String?
    ) async throws -> ProjectSessionSummary
    func sendProjectPmMessage(projectId: String, text: String) async throws -> String
}

public extension ProjectRepository {
    func fetchEarlierTurns(sessionId: String, beforeTurnId: String) async throws -> ProjectSessionDetail {
        ProjectSessionDetail(
            session: ProjectSessionSummary(id: sessionId, projectId: "", title: "", status: "idle"),
            messages: [],
            hasMoreTurns: false,
            earlierTurns: 0,
            oldestTurnId: nil
        )
    }

    func compactSession(sessionId: String, focus: String?) async throws {
        throw DomainError.invalidInput("문맥 압축을 실행할 수 있는 연결이 없습니다.")
    }

    func fetchProjectsWithCapabilities() async throws -> (projects: [ProjectSummary], capabilities: PhaseBServerCapabilities) {
        (projects: try await fetchProjects(), capabilities: .unavailable)
    }

    func fetchProjectsSnapshot() async throws -> (projects: [ProjectSummary], capabilities: PhaseBServerCapabilities, projectlessSessions: [ProjectSessionSummary]) {
        let loaded = try await fetchProjectsWithCapabilities()
        return (projects: loaded.projects, capabilities: loaded.capabilities, projectlessSessions: [])
    }

    func fetchServerCapabilities() async throws -> PhaseBServerCapabilities {
        .unavailable
    }

    func createSideChat(
        sessionId: String,
        turnId: String?,
        question: String?
    ) async throws -> ProjectSessionSummary {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: "이 저장소는 곁가지 질문을 지원하지 않습니다."
        )
    }

    func sendProjectPmMessage(projectId: String, text: String) async throws -> String {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: "이 저장소는 PM 전달을 지원하지 않습니다."
        )
    }

    func fetchProjectMaterials(
        projectId: String,
        limit: Int = 20,
        query: String? = nil
    ) async throws -> ProjectMaterialListResult {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: "현재 서버에서는 프로젝트 최근 자료 조회를 지원하지 않습니다."
        )
    }

    func fetchProjectMaterialPreview(
        projectId: String,
        materialId: String,
        forSend: Bool = false
    ) async throws -> ProjectMaterialPreview {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: "현재 서버에서는 자료 미리보기를 지원하지 않습니다."
        )
    }

    func createSession(_ input: CreateSessionInput) async throws -> ProjectSessionSummary {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: "새 세션 생성을 지원하지 않는 저장소입니다."
        )
    }

    func sendOrchestratorPrompt(
        _ prompt: String,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft]
    ) async throws -> OrchestratorPromptReceipt {
        try await sendOrchestratorPrompt(prompt, model: model)
    }

    func sendOrchestratorPrompt(
        _ prompt: String,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft],
        materialRef: MaterialRef?
    ) async throws -> OrchestratorPromptReceipt {
        try await sendOrchestratorPrompt(prompt, model: model, attachments: attachments)
    }

    func sendSessionMessage(
        sessionId: String,
        text: String,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft]
    ) async throws -> String {
        try await sendSessionMessage(sessionId: sessionId, text: text, model: model)
    }

    func sendSessionMessage(
        sessionId: String,
        text: String,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft],
        materialRef: MaterialRef?
    ) async throws -> String {
        try await sendSessionMessage(
            sessionId: sessionId,
            text: text,
            model: model,
            attachments: attachments
        )
    }

    func sendSessionMessage(
        sessionId: String,
        text: String,
        model: ComposerModel?,
        attachments: [ChatAttachmentDraft],
        materialRef: MaterialRef?,
        quoteRefs: [QuoteRef],
        excludeMemoryIds: [String],
        clientMessageId: String?
    ) async throws -> String {
        try await sendSessionMessage(
            sessionId: sessionId,
            text: text,
            model: model,
            attachments: attachments,
            materialRef: materialRef
        )
    }

    func interruptSession(sessionId: String) async throws -> String {
        "interrupted"
    }

    func sendQueuedMessageNow(sessionId: String, messageId: String) async throws -> [QueuedSessionMessage]? {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: "이 저장소에서는 대기 말을 바로 보낼 수 없습니다."
        )
    }

    func deleteQueuedMessage(sessionId: String, messageId: String) async throws -> [QueuedSessionMessage]? {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: "이 저장소에서는 대기 말을 취소할 수 없습니다."
        )
    }

    func respondToSessionQuestion(
        sessionId: String,
        requestId: String,
        response: SessionQuestionResponse
    ) async throws {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: "이 저장소에서는 질문에 답할 수 없습니다."
        )
    }

    func stopSubagent(
        sessionId: String,
        itemId: String,
        controlId: String
    ) async throws -> SubagentStopStatus {
        throw DomainError.serverRefused(
            code: "subagent_not_controllable",
            message: "이 하위 에이전트는 개별 멈춤을 지원하지 않습니다."
        )
    }

    func sendHomeProjectRequest(_ input: HomeProjectRequestInput) async throws -> HomeProjectRequestResult {
        throw DomainError.serverRefused(code: "unsupported", message: "프로젝트 직접 요청을 지원하지 않습니다.")
    }

    func confirmHomeProjectRequest(
        bindingId: String,
        input: ConfirmHomeProjectRequestInput
    ) async throws -> HomeProjectRequestResult {
        throw DomainError.serverRefused(code: "unsupported", message: "프로젝트 대상 확정을 지원하지 않습니다.")
    }
}

public protocol EstopRepository: Sendable {
    func fetchEstopState() async throws -> EstopState
    func engageEstop(reason: String) async throws -> EstopState
    /// Step 1 of a mobile release: a single-use challenge bound to this device and the E-Stop epoch.
    func requestReleaseChallenge() async throws -> BiometricChallenge
    /// `biometricSignature` is the base64 DER signature over the challenge's `signingPayload`.
    func releaseEstop(challengeId: String, biometricSignature: String) async throws -> EstopState
}

public protocol BoardRepository: Sendable {
    /// Runs from `GET /api/af/state` and pending bot approvals, mapped to board cards.
    func fetchBoard() async throws -> BoardSnapshot
}

public protocol NotificationRepository: Sendable {
    func fetchNotifications() async throws -> [NotificationItem]
    func dismissNotifications(ids: [String]) async throws -> InboxDismissResult
    func resolveNotification(id: String) async throws
    func retryNotification(id: String) async throws
}

public extension NotificationRepository {
    func dismissNotifications(ids: [String]) async throws -> InboxDismissResult {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: "이 저장소에서는 알림을 치울 수 없습니다."
        )
    }

    func resolveNotification(id: String) async throws {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: "이 저장소는 알림 해결을 지원하지 않습니다."
        )
    }

    func retryNotification(id: String) async throws {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: "이 저장소는 알림 재시도를 지원하지 않습니다."
        )
    }
}

public protocol UsageRepository: Sendable {
    func fetchUsage(now: Date) async throws -> UsageOverview
}

public protocol IncidentRepository: Sendable {
    func fetchIncidents() async throws -> IncidentOverview
}

public protocol EvidenceRepository: Sendable {
    func fetchEvidence(project: String, run: String, state: CardState, title: String, pullRequests: [RunPullRequest]) async throws -> RunEvidence
    func performAction(project: String, run: String, action: RunAction, answer: RunActionAnswer) async throws -> ActionResult
    /// Image bytes for one visual artifact, already checked against the recorded SHA-256.
    func fetchEvidenceImage(_ item: VisualEvidenceItem) async throws -> Data
}

public protocol DeviceRepository: Sendable {
    func fetchDevices() async throws -> DeviceDirectory
    /// A paired phone can only revoke itself; other devices are revoked on the desktop.
    func revokeCurrentDevice() async throws
    /// Registers this phone's biometric public key (base64 SPKI). The server refuses a second key.
    func registerBiometricKey(publicKey: String) async throws
}

public protocol PushRegistrationRepository: Sendable {
    /// Registers this device's APNs token with the connected Desk.
    func registerApnsToken(_ token: String, quietHours: QuietHoursSchedule?) async throws
}

public extension PushRegistrationRepository {
    func registerApnsToken(_ token: String) async throws {
        try await registerApnsToken(token, quietHours: nil)
    }
}

public protocol HostModeRepository: Sendable {
    func fetchHostStatus() async throws -> HostStatus
    func resumeHost() async throws -> HostResumeResponse
}

public protocol QaRepository: Sendable {
    func fetchQaNodes() async throws -> QaNodesSnapshot
    func fetchQaRequests(projectId: String?, afRun: String?) async throws -> [QaRequest]
    func fetchQaRequest(requestId: String) async throws -> QaRequest
    func approveQaRequest(requestId: String, expectedPayloadSha256: String) async throws -> QaRequest
    func discardQaRequest(requestId: String) async throws -> QaRequest
    func cancelQaAttempt(requestId: String, platform: QaPlatform, attempt: Int) async throws -> QaAttempt
    func rerunQaPlatform(requestId: String, platform: QaPlatform) async throws -> QaAttempt
    /// Authenticated artifact bytes verified against both `X-Content-SHA256` and `artifact.sha256`.
    func fetchQaArtifactData(requestId: String, platform: QaPlatform, attempt: Int, artifact: QaArtifact) async throws -> Data
}

public extension QaRepository {
    func fetchQaNodes() async throws -> QaNodesSnapshot {
        QaNodesSnapshot()
    }
}

public protocol HealthStudioRepository: Sendable {
    func fetchBotSkillHealthSummary(days: Int) async throws -> BotSkillHealthSummary
    func fetchOncallReproRuns(limit: Int) async throws -> OncallReproRunsSnapshot
    func createOncallReproPlan(_ input: CreateOncallReproPlanInput) async throws -> OncallReproPlan
    func fetchHillClimbRuns(limit: Int) async throws -> HillClimbRunsSnapshot
}

public protocol ConnectionRepository: Sendable {
    func loadProfiles() async -> [RemoteHostProfile]
    func activeProfile() async -> RemoteHostProfile?
    func saveProfile(_ profile: RemoteHostProfile, bearerToken: String?) async throws
    func selectProfile(id: String) async throws -> RemoteHostProfile
    func deleteProfile(id: String) async throws
    func checkHealth(profile: RemoteHostProfile) async throws -> ServerHealth
    /// Spends the single-use exchange code; `environmentId` must come from the host's own environment read.
    func exchangePairing(
        payload: PairingPayload,
        environmentId: String,
        deviceLabel: String,
        biometricPublicKey: String?
    ) async throws -> (profile: RemoteHostProfile, bearerToken: String)
    func currentVpnStatus() async -> VpnInterfaceStatus
    /// Unauthenticated host facts shown while the user compares hosts during pairing.
    func fetchHostEnvironment(baseURL: URL) async throws -> HostEnvironment
}

public protocol BiometricAuthenticator: Sendable {
    func authenticate(reason: String) async -> Result<Void, DomainError>
}

/// A server challenge the biometric key must sign. `signingPayload` is signed byte for byte.
public struct BiometricChallenge: Sendable, Equatable {
    public let id: String
    public let signingPayload: String

    public init(id: String, signingPayload: String) {
        self.id = id
        self.signingPayload = signingPayload
    }
}

/// The device's hardware-bound biometric key. The private key never leaves the secure hardware and
/// is released only after a strong biometric; a signature is the proof the server accepts.
public protocol BiometricSigner: Sendable {
    var isHardwareSecureEnclaveAvailable: Bool { get }
    /// Base64 X.509 SPKI of the existing key, or nil when none was created.
    func existingPublicKey() -> String?
    /// Returns the existing key or creates one. Throws when this device cannot hold such a key.
    func createKeyIfNeeded() throws -> String
    /// Shows the biometric prompt and signs the UTF-8 bytes of `payload`; returns base64 DER ECDSA.
    func sign(payload: String, reason: String) async -> Result<String, DomainError>
}

public extension BiometricSigner {
    var isHardwareSecureEnclaveAvailable: Bool { true }
}

/// Wraps a raw ANSI x9.63 P-256 public key into X.509 SubjectPublicKeyInfo DER.
public enum P256SPKI {
    private static let header: [UInt8] = [
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01,
        0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00
    ]

    public static func encode(x963 raw: Data) -> Data? {
        guard raw.count == 65, raw.first == 0x04 else { return nil }
        return Data(header) + raw
    }
}
