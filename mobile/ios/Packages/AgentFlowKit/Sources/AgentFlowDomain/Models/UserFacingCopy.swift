import Foundation

public enum ApprovalMode: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case askEveryTime = "ask_every_time"
    case autoReview = "auto_review"
    case doNotAsk = "do_not_ask"

    public init(autonomyLevel: Int) {
        switch autonomyLevel {
        case ...0:
            self = .askEveryTime
        case 1:
            self = .autoReview
        default:
            self = .doNotAsk
        }
    }

    public var labelKo: String {
        switch self {
        case .askEveryTime: return "매번 확인"
        case .autoReview: return "위험할 때만 확인"
        case .doNotAsk: return "바로 실행"
        }
    }
}

public enum UserFacingCopy {
    public static let noProjectTitle = "프로젝트 없이"
    public static let confirmationsTitle = "확인"
    public static let projectsTitle = "프로젝트"
    public static let botsTitle = "봇"
    public static let projectWorkPrSectionTitle = "작업 · PR"
    public static let homeAssistantName = "Nara"
    public static let verifiedCompleteLabel = "완료·검증됨"
    public static let readyToMergeLabel = "머지 준비"
    public static let awaitingVerificationLabel = "변경 검증 대기"
    public static let openReportLabel = "보고서 열기"
    public static let needsConfirmationLabel = "확인 필요"
    public static let diagnosticsSectionTitle = "문제 해결 정보"

    public static func botRoleLabelKo(_ rawRole: String) -> String {
        switch rawRole.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "", "general":
            return "일반 봇"
        case "coding", "coding_coordinator", "engineer", "dev":
            return "코딩 전문가"
        case "codebase-gardener", "codebase_gardener", "gardener":
            return "프로젝트 개선"
        case "research", "researcher":
            return "리서치 전문가"
        case "ops", "operations":
            return "운영 전문가"
        case "finance", "treasurer":
            return "재무 전문가"
        case "pm", "orchestrator", "coordinator":
            return "작업 조율"
        default:
            return rawRole
        }
    }

    public static func isManualHaltReason(_ rawReason: String?) -> Bool {
        let normalized = rawReason?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        return ["manual_halt", "manual_stop", "owner_stop", "user_stopped", "user_halt"].contains(normalized)
    }

    public static func roomHaltReasonLabelKo(_ rawReason: String?) -> String? {
        guard let trimmed = rawReason?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        let code = trimmed.prefix(while: { $0 != ":" }).lowercased()
        if isManualHaltReason(code) {
            return "사용자가 대화를 멈췄습니다."
        }
        switch code {
        case "estop", "estop_active", "e_estop":
            return "전체 봇 멈춤으로 중단되었습니다."
        case "loop_detected", "max_hops", "hop_limit", "halted_loop":
            return "반복 한도에 도달해 중단되었습니다."
        case "budget_exceeded", "token_budget_exceeded", "token_budget", "halted_budget":
            return "토큰 예산 한도에 도달해 중단되었습니다."
        case "timeout", "turn_timeout":
            return "응답 시간을 초과해 중단되었습니다."
        case "owner_stopped":
            return "사용자가 대화를 멈췄습니다."
        case "owner_deleted":
            return "사용자가 대화를 삭제해 중단되었습니다."
        case "max_hops_exceeded":
            return "봇끼리 주고받을 수 있는 횟수를 넘어 멈췄습니다."
        case "duplicate_edge", "duplicate_brief":
            return "같은 전달이 되풀이되어 멈췄습니다."
        case "max_bot_visits_exceeded":
            return "한 봇에게 전달이 너무 많이 몰려 멈췄습니다."
        case "room_member_unavailable":
            return "대화의 봇을 사용할 수 없어 중단되었습니다."
        case "room_attachment_unavailable":
            return "첨부 파일이나 자료를 불러오지 못해 중단되었습니다."
        case "room_target_unavailable":
            return "답장할 대상 봇을 사용할 수 없어 중단되었습니다."
        case "room_admission_failed":
            return "봇 실행을 시작하지 못해 중단되었습니다."
        case "room_queue_launch_uncertain":
            return "대기열 실행 상태를 확인하지 못해 중단되었습니다."
        case "invalid_reply_target":
            return "답장 대상 설정이 올바르지 않아 중단되었습니다."
        default:
            if containsHangul(trimmed) { return trimmed }
            return "실행이 중단되었습니다."
        }
    }

    public static func roomStateLabelKo(_ rawState: String, haltReason: String? = nil) -> String {
        let normalized = rawState.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if isManualHaltReason(haltReason) && (normalized.hasPrefix("halted") || normalized == "stopped" || normalized == "paused") {
            return "직접 멈춤"
        }
        switch normalized {
        case "active", "running", "turn_active", "routing":
            return "진행 중"
        case "awaiting_owner":
            return "확인 대기"
        case "completed":
            return "완료"
        case "halted_loop":
            return "반복 중단"
        case "halted_budget":
            return "예산 중단"
        case "halted", "stopped":
            return "중단됨"
        case "estopped":
            return "전체 정지"
        case "paused":
            return "멈춤"
        case "idle":
            return "준비됨"
        case "closed", "archived":
            return "보관됨"
        default:
            return normalized.isEmpty ? "활성" : (containsHangul(rawState) ? rawState : "활성")
        }
    }

    public static func boardKindLabelKo(_ rawTag: String?) -> String? {
        guard let rawTag, !rawTag.isEmpty else { return nil }
        switch rawTag.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "approval":
            return "확인 요청"
        case "pr_review":
            return "PR 검토"
        case "run_failed", "attach_failed":
            return "실행 중단"
        case "attach_stalled":
            return "워커 연결 멈춤"
        case "cleanup_failed":
            return "정리 필요"
        case "question":
            return "질문"
        case "conflict":
            return "충돌"
        case "spec_approval":
            return "계획 확인"
        case "triage":
            return "분류 확인"
        case "setup_change":
            return "설정 변경"
        case "handover":
            return "넘겨받기"
        case "escalated":
            return "상위 확인"
        case "info":
            return "안내"
        default:
            return nil
        }
    }

    public static func sessionAutonomyLabelKo(_ raw: String?) -> String? {
        guard let normalized = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !normalized.isEmpty else {
            return nil
        }
        switch normalized {
        case "read_only", "readonly":
            return "읽기 전용"
        case "supervised":
            return "승인 후 실행"
        case "auto":
            return "자동"
        case "full":
            return "전체 허용"
        default:
            return nil
        }
    }

    public static func sessionAutonomyDescriptionKo(_ raw: String?) -> String? {
        guard let normalized = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !normalized.isEmpty else {
            return nil
        }
        switch normalized {
        case "read_only", "readonly":
            return "파일을 읽기만 해요. 고치거나 커밋하지 않아요."
        case "supervised":
            return "파일을 고치거나 명령을 실행하기 전에 물어봐요. 묻는 기능이 없는 프로바이더는 묻는 대신 파일을 고치지 않아요."
        case "auto":
            return "보통 작업은 묻지 않고 진행해요."
        case "full":
            return "묻지 않고 모두 실행해요."
        default:
            return nil
        }
    }

    public static let runApprovalNeedsRunScreen = "이 작업은 여기서 승인하거나 거절할 수 없어요. 작업 화면에서 상태를 확인해 주세요."
    public static let runApprovalHasNoReject = "작업 승인에는 거절 명령이 없어요. 그만두려면 작업 화면에서 작업을 끝내 주세요."

    public static func refusalMessageKo(code: String, fallback: String) -> String {
        switch code {
        case "empty_plan_approval":
            return "빈 계획은 승인할 수 없어요. 계획을 작성한 뒤 다시 요청해 주세요."
        case "desktop_owner_required", "owner_approval_required":
            return "이 요청은 데스크톱에서 직접 확인해야 합니다."
        case "action_unavailable":
            return "작업 상태가 바뀌어 실행하지 않았어요. 새 상태를 확인해 주세요."
        case "biometric_verification_required":
            return "모바일에서 승인하려면 Face ID 확인이 필요합니다."
        case "mobile_readonly", "mobile_scope_denied":
            return koreanFallback(fallback) ?? "보기 전용으로 연결된 기기에서는 실행할 수 없습니다."
        case "policy_epoch_stale":
            return "안전 정책이 바뀌어 이전 요청은 처리할 수 없습니다. 최신 목록을 확인해 주세요."
        case "approval_expired":
            return "확인 유효 시간이 지나 처리할 수 없습니다."
        case "run_state_not_waiting_human_wall":
            return "이미 끝났거나 기다리는 작업이 없어서 처리하지 못했어요."
        case "busy":
            return "다른 작업이 진행 중입니다. 잠시 후 다시 시도해 주세요."
        case "payload_mismatch":
            return "확인한 요청 내용이 바뀌었습니다. 최신 QA 요청을 다시 확인해 주세요."
        case "host_boot_hold":
            return "호스트가 재개 대기 상태입니다. 먼저 호스트를 재개한 뒤 다시 시도해 주세요."
        case "needs_you_run_not_found":
            return "이미 취소됐거나 끝난 실행입니다"
        case "host_resume_forbidden":
            return "격리 또는 복원 진행 중인 호스트는 모바일에서 재개할 수 없습니다."
        case "remote_unreachable":
            return "원격 호스트와 연결이 끊어져 접수 여부를 확인하지 못했습니다."
        case "E_ESTOP", "estop_active":
            return "전체 봇 멈춤이 켜져 있어 실행할 수 없습니다."
        case "local_confirmation_required":
            return "연결 추가·수정은 데스크톱에서만 할 수 있습니다."
        case "invalid_datetime":
            return "올바르지 않은 날짜 또는 시간 형식입니다. 달력 날짜와 시각(00:00–23:59)을 확인해 주세요."
        case "biometric_key_missing":
            return "이 기기의 Face ID 인증 키가 등록되어 있지 않습니다. 기기를 다시 연결하거나 데스크톱에서 처리해 주세요."
        case "biometric_verification_failed", "invalid_biometric_signature":
            return "Face ID 확인에 실패했습니다. 다시 시도해 주세요."
        case "biometric_required":
            return "Face ID 확인을 마치지 못해 처리하지 않았습니다. 다시 시도해 주세요."
        case "release_challenge_invalid":
            return "해제 확인 시간이 지났습니다. 다시 시도해 주세요."
        case "estop_not_active":
            return "전체 봇 멈춤이 이미 해제되었습니다."
        case "note_forgotten", "invalid_note_status":
            return "이미 철회되었거나 바꿀 수 없는 기억입니다."
        case "memory_revision_conflict", "revision_conflict", "stale_revision":
            return "다른 기기나 턴에서 먼저 변경되었습니다. 최신 목록을 다시 불러와 확인해 주세요."
        case "bot_not_turn_owner":
            return "현재 응답 중인 봇이 아니어서 멈출 수 없습니다."
        case "card_already_settled":
            return "이미 처리된 카드입니다."
        case "card_expired":
            return "만료된 카드입니다."
        case "card_not_found":
            return "해당 카드를 찾을 수 없습니다."
        case "request_already_settled", "turn_not_active", "ticket_already_consumed":
            return "이미 처리되었거나 답할 시간이 지난 요청입니다."
        case "request_not_found":
            return "서버에서 해당 요청을 찾을 수 없습니다."
        case "approval_not_found", "tool_approval_not_found":
            return "승인 요청을 찾을 수 없습니다. 이미 처리됐거나 만료됐을 수 있습니다."
        case "session_not_found", "room_not_found":
            return "대화를 찾을 수 없습니다. 삭제됐거나 다른 컴퓨터에 있는 대화일 수 있습니다."
        case "bot_not_found":
            return "봇을 찾을 수 없습니다. 삭제됐거나 다른 컴퓨터에 있는 봇일 수 있습니다."
        case "session_archived":
            return "보관된 대화에서는 처리할 수 없습니다."
        case "held_messages_pending":
            return "멈춘 말이 남아 있어 보관할 수 없습니다. 연결된 컴퓨터에서 보내거나 지운 뒤 다시 시도해 주세요."
        case "turn_not_found":
            return "고른 답변을 찾을 수 없습니다. 대화를 다시 불러온 뒤 시도해 주세요."
        case "invalid_question_answer", "invalid_runtime_response":
            return "서버가 이 답을 받지 않았습니다. 답을 고쳐 다시 보내 주세요."
        case "unauthorized", "sign_in_required", "token_revoked", "http_401":
            return "인증이 만료되었거나 해제되었습니다. 기기를 다시 연결해 주세요."
        case "forbidden", "readonly_forbidden", "forbidden_origin", "tool_approval_actor_forbidden", "http_403":
            return "이 기기에는 요청을 실행할 권한이 없습니다."
        case "http_404":
            return "요청한 항목을 서버에서 찾을 수 없습니다."
        case "http_409":
            return "상태가 바뀌어 요청을 처리할 수 없습니다. 화면을 새로고침한 뒤 다시 시도해 주세요."
        case "http_429":
            return "요청이 너무 많습니다. 잠시 후 다시 시도해 주세요."
        case "http_500", "http_502", "http_503", "http_504":
            return "서버에서 요청을 처리하지 못했습니다. 잠시 후 다시 시도해 주세요."
        case "material_permission_denied", "project_forbidden",
             "material_unavailable", "material_not_found", "material_version_mismatch",
             "material_recipient_mismatch", "material_request_mismatch":
            return MaterialSendRefusalKind.parse(code: code)?.userFacingMessageKo ?? "첨부한 자료를 사용할 수 없습니다."
        case "invalid_checklist_input", "checklist_conversation_mismatch", "checklist_approval_block_conflict":
            return BotResultChecklistRefusalKind.parse(code: code)?.userFacingMessageKo ?? "체크리스트 요청을 처리하지 못했습니다."
        case "source_revision_mismatch", "source_item_not_found", "approval_revoked",
             "idempotency_key_conflict", "cross_scope_recall_forbidden",
             "recall_budget_exceeded", "recall_permission_denied", "recall_memory_not_found":
            return ConversationRecallPolicy.classifyCode(code, fallbackMessage: fallback).userFacingMessageKo
        case "approval_already_consumed", "approval_already_consumed_or_mismatched", "approval_not_pending":
            return "다른 기기에서 먼저 답했거나 요청 상태가 바뀌었어요. 목록을 다시 확인해 주세요."
        case "policy_epoch_mismatch":
            return "안전 정책이 바뀌어 이전 요청은 처리할 수 없습니다. 최신 목록을 확인해 주세요."
        case "script_approval_denied":
            return "이 실행에서 쓰지 않기로 정한 스크립트예요."
        case "script_approval_rejected":
            return "내용이나 정책이 바뀌어 다시 승인이 필요해요."
        case "script_execution_not_approved":
            return "스크립트가 든 스킬은 승인한 뒤에만 쓸 수 있어요."
        case "capability_unavailable":
            return koreanFallback(fallback) ?? "현재 서버에서 이 기능을 지원하지 않습니다."
        case "not_accepted":
            return koreanFallback(fallback) ?? "요청이 접수되지 않았습니다. 상태를 다시 확인해 주세요."
        default:
            if let message = koreanFallback(fallback) { return message }
            let cleanCode = code.trimmingCharacters(in: .whitespacesAndNewlines)
            return cleanCode.isEmpty ? "처리하지 못했습니다." : "처리하지 못했습니다 (\(cleanCode))."
        }
    }

    private static func koreanFallback(_ fallback: String) -> String? {
        let trimmed = fallback.trimmingCharacters(in: .whitespacesAndNewlines)
        return containsHangul(trimmed) ? trimmed : nil
    }

    public static func containsHangul(_ text: String) -> Bool {
        text.unicodeScalars.contains { scalar in
            (0xAC00...0xD7A3).contains(scalar.value)
                || (0x1100...0x11FF).contains(scalar.value)
                || (0x3130...0x318F).contains(scalar.value)
        }
    }

    public static func transportErrorMessageKo(_ kind: TransportFailureKind) -> String {
        switch kind {
        case .hostNotFound:
            return "서버 주소를 찾을 수 없습니다. 연결 설정을 확인해 주세요."
        case .hostUnreachable:
            return "서버에 연결할 수 없습니다. 네트워크 상태를 확인한 뒤 다시 시도해 주세요."
        case .tlsFailed:
            return "보안 연결(TLS)을 확인하지 못했습니다. 서버 인증서를 확인해 주세요."
        case .timedOut:
            return "서버 응답 시간이 초과되었습니다. 잠시 후 다시 시도해 주세요."
        case .connectionLost:
            return "서버와의 연결이 끊어졌습니다. 잠시 후 다시 시도해 주세요."
        case .other:
            return "네트워크 오류로 요청을 처리하지 못했습니다. 잠시 후 다시 시도해 주세요."
        }
    }

    private static let connectionErrorMarkers = [
        TransportFailureKind.hostNotFound, .hostUnreachable, .timedOut, .connectionLost, .other
    ].map(transportErrorMessageKo) + [
        "timed out", "offline", "could not connect", "cannot connect", "connection refused",
        "network connection was lost", "not connected to the internet",
        "오프라인", "연결할 수 없", "연결이 끊어", "서버에 연결", "네트워크 연결", "응답 시간이 초과"
    ]

    public static func isConnectionErrorMessage(_ message: String?) -> Bool {
        guard let lower = message?.lowercased() else { return false }
        return connectionErrorMarkers.contains { lower.contains($0) }
    }

    public static func actorLabelKo(_ rawActor: String) -> String {
        let actor = rawActor.trimmingCharacters(in: .whitespacesAndNewlines)
        switch actor.prefix(while: { $0 != ":" }).lowercased() {
        case "mobile": return "휴대폰"
        case "owner": return "데스크톱"
        case "ssh_attach": return "SSH 연결"
        case "bot": return "봇"
        default: return actor
        }
    }

    public static func runStateLabelKo(_ rawState: String) -> String {
        let state = rawState.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
        if let card = CardState(rawValue: state) { return card.localizedLabelKo }
        switch state {
        case "RUNNING", "STARTING", "TURN_ACTIVE": return "실행 중"
        case "PENDING": return "대기 중"
        case "WAITING_APPROVAL", "AWAITING_OWNER": return "승인 대기"
        case "WAITING_HANDOFF", "WAITING_DELEGATION": return "다른 봇의 답을 기다리는 중"
        case "WAITING_HUMAN_WALL": return "사람의 확인을 기다리는 중"
        case "COMPLETED", "DONE", "DONE_VERIFIED": return "완료"
        case "STOPPED", "INTERRUPTED", "HALTED", "HALTED_LOOP": return "멈춤"
        case "HALTED_BUDGET": return "사용 한도에 닿아 멈춤"
        case "FAILED", "ERROR": return "오류"
        default: return "상태 확인 필요"
        }
    }

    public static func channelName(_ kind: String) -> String {
        switch kind.lowercased() {
        case "slack": return "Slack"
        case "telegram": return "Telegram"
        case "discord": return "Discord"
        case "whatsapp": return "WhatsApp"
        case "gmail": return "Gmail"
        case "imap_smtp": return "IMAP"
        case "x": return "X"
        case "threads": return "Threads"
        case "linkedin": return "LinkedIn"
        default: return kind
        }
    }

    public static func channelScopeLabelKo(_ rawScope: String) -> String {
        switch rawScope.trimmingCharacters(in: .whitespacesAndNewlines) {
        case "board:read": return "작업 현황 보기"
        case "request:start": return "작업 요청"
        case "action:approve": return "승인"
        case "run:abort": return "실행 중단"
        default: return "알 수 없는 권한"
        }
    }

    public static func urlErrorMessageKo(_ error: URLError) -> String {
        switch error.code {
        case .cannotFindHost, .dnsLookupFailed:
            return transportErrorMessageKo(.hostNotFound)
        case .cannotConnectToHost, .notConnectedToInternet, .internationalRoamingOff, .dataNotAllowed, .callIsActive:
            return transportErrorMessageKo(.hostUnreachable)
        case .secureConnectionFailed, .serverCertificateHasBadDate, .serverCertificateUntrusted,
             .serverCertificateHasUnknownRoot, .serverCertificateNotYetValid, .clientCertificateRejected,
             .clientCertificateRequired, .appTransportSecurityRequiresSecureConnection:
            return transportErrorMessageKo(.tlsFailed)
        case .timedOut:
            return transportErrorMessageKo(.timedOut)
        case .networkConnectionLost:
            return transportErrorMessageKo(.connectionLost)
        default:
            return transportErrorMessageKo(.other)
        }
    }

    public static func sanitizeRawMessageKo(_ raw: String, defaultMessage: String = "처리하지 못했습니다.") -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return defaultMessage }
        if containsHangul(trimmed) { return trimmed }
        let lower = trimmed.lowercased()
        if lower.contains("timed out") { return transportErrorMessageKo(.timedOut) }
        if lower.contains("connection was lost") { return transportErrorMessageKo(.connectionLost) }
        if lower.contains("could not connect") || lower.contains("not connected to the internet") || lower.contains("offline") {
            return transportErrorMessageKo(.hostUnreachable)
        }
        if trimmed == "HTTP 401" { return refusalMessageKo(code: "http_401", fallback: "") }
        if trimmed == "HTTP 403" { return refusalMessageKo(code: "http_403", fallback: "") }
        if trimmed == "HTTP 404" { return refusalMessageKo(code: "http_404", fallback: "") }
        if trimmed == "HTTP 409" { return refusalMessageKo(code: "http_409", fallback: "") }
        if trimmed.hasPrefix("HTTP 5") { return refusalMessageKo(code: "http_500", fallback: "") }
        return defaultMessage
    }

    public static func errorMessageKo(_ error: Error) -> String {
        if let domainError = error as? DomainError {
            return domainError.userFacingMessageKo
        }
        if let urlError = error as? URLError {
            return urlErrorMessageKo(urlError)
        }
        if error is DecodingError {
            return "서버 응답 형식을 읽지 못했습니다. 잠시 후 다시 시도해 주세요."
        }
        return sanitizeRawMessageKo(error.localizedDescription, defaultMessage: "처리하지 못했습니다. 잠시 후 다시 시도해 주세요.")
    }

    public static func toolRiskLevelLabelKo(_ rawRisk: String) -> String {
        switch rawRisk.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "low": return "낮은 위험"
        case "medium": return "보통 위험"
        case "high": return "높은 위험"
        case "critical": return "매우 높은 위험"
        default: return "위험 확인 필요"
        }
    }

    public static func isOpaqueIdentifier(_ value: String) -> Bool {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        if UUID(uuidString: trimmed) != nil { return true }
        let stripped = trimmed
            .replacingOccurrences(of: "proj-", with: "")
            .replacingOccurrences(of: "sess-", with: "")
            .replacingOccurrences(of: "run-", with: "")
        return UUID(uuidString: stripped) != nil
    }

    public static let koreanLocale = Locale(identifier: "ko_KR")

    public static func formatDateTimeKo(
        _ date: Date,
        dateStyle: Date.FormatStyle.DateStyle = .numeric
    ) -> String {
        date.formatted(
            Date.FormatStyle(date: dateStyle, time: .shortened, locale: koreanLocale)
        )
    }

    public static func formatIsoDateTimeKo(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "확인할 수 없음" }
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let date = fractional.date(from: trimmed) {
            return formatDateTimeKo(date)
        }
        let standard = ISO8601DateFormatter()
        standard.formatOptions = [.withInternetDateTime]
        if let date = standard.date(from: trimmed) {
            return formatDateTimeKo(date)
        }
        return trimmed
    }

    public static func homeProjectRequestErrorKo(code: String?, fallback: String) -> String {
        let cleanCode = code?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        let trimmed = fallback.trimmingCharacters(in: .whitespacesAndNewlines)
        let lower = trimmed.lowercased()
        if cleanCode == "estop_active" || cleanCode == "e_estop" || lower.contains("estop_active") {
            return "전체 정지가 켜져 있어 요청을 전달할 수 없어요. 정지를 해제한 뒤 다시 시도해 주세요."
        }
        if cleanCode == "target_epoch_mismatch" || lower.contains("target_epoch_mismatch") {
            return "프로젝트 상태가 바뀌어 요청을 전달하지 못했어요. 목록을 확인한 뒤 다시 시도해 주세요."
        }
        if cleanCode == "binding_already_consumed"
            || cleanCode == "binding_not_pending"
            || cleanCode == "request_id_reused"
            || cleanCode == "home_message_already_bound"
            || lower.contains("binding_already_consumed")
            || lower.contains("binding_not_pending")
            || lower.contains("request_id_reused")
            || lower.contains("home_message_already_bound") {
            return "이미 처리된 요청이에요. 새 요청을 다시 보내 주세요."
        }
        if cleanCode == "binding_not_found" || lower.contains("binding_not_found") {
            return "요청 정보를 찾지 못했어요. 새 요청을 다시 보내 주세요."
        }
        if cleanCode == "raw_sha256_mismatch" || lower.contains("raw_sha256_mismatch") {
            return "원래 요청 내용과 달라 확인하지 못했어요. 다시 요청해 주세요."
        }
        if cleanCode == "target_not_candidate" || lower.contains("target_not_candidate") {
            return "선택한 프로젝트가 후보 목록에 없어요. 후보 중에서 다시 선택해 주세요."
        }
        if cleanCode == "target_required" || lower.contains("target_required") {
            return "요청을 보낼 프로젝트를 선택하거나 이름을 입력해 주세요."
        }
        if cleanCode == "turn_budget_exhausted" || lower.contains("turn_budget_exhausted") {
            return "이 요청의 자동 전달 한도에 도달했어요. 프로젝트 PM 대화에서 이어서 진행해 주세요."
        }
        if cleanCode == "project_not_found" || lower.contains("project_not_found") {
            return "대상 프로젝트를 찾지 못했어요. 활성 프로젝트인지 확인해 주세요."
        }
        if let materialRefusal = MaterialSendRefusalKind.parse(code: cleanCode) {
            return materialRefusal.userFacingMessageKo
        }
        if cleanCode == "mobile_readonly" || cleanCode == "mobile_scope_denied" {
            return "보기 전용으로 연결된 기기에서는 요청을 보내거나 확정할 수 없어요."
        }
        if !trimmed.isEmpty && containsHangul(trimmed) { return trimmed }
        return cleanCode.isEmpty ? "요청을 처리하지 못했어요." : "요청을 처리하지 못했어요 (\(cleanCode))."
    }

    public static let globalHaltLabel = "전체 봇 멈춤"
    public static let pauseThisBotLabel = "이 봇 멈추기"
    public static let resumeBotLabel = "다시 켜기"
    public static let pauseThisBotConfirmAction = "멈추기"

    public static func pauseThisBotScopeNotice(botName: String) -> String {
        let name = botName.trimmingCharacters(in: .whitespacesAndNewlines)
        let subject = name.isEmpty ? "이 봇" : name
        return "\(subject)에만 적용합니다. 다른 봇은 그대로 작동합니다."
    }
    public static let approveLabel = "승인"
    public static let denyLabel = "거절"
    public static let builtInBrowserTitle = "내장 브라우저"
    public static let botCatalogTitle = "봇 카탈로그"
    public static let botCatalogDesktopOnlyNotice = "데스크톱에서 설치할 수 있습니다"
    public static let scheduleDesktopOnlyNotice = "스케줄 추가·수정은 데스크톱에서만"
    public static let connectorHealthTitle = "연결 상태"
    public static let connectorDesktopOnlyNotice = "연결 추가·수정은 데스크톱에서만"
    public static let deleteBotConfirmTitle = "봇을 삭제할까요?"
    public static let deleteBotLabel = "봇 삭제"

    public static func deleteBotConfirmMessage(botName: String) -> String {
        let name = botName.trimmingCharacters(in: .whitespacesAndNewlines)
        let subject = name.isEmpty ? "이 봇" : botSubjectKo(name)
        return "\(subject)을 보관해 목록에서 숨깁니다. 대화 기록과 기억은 남습니다. 대기 요청은 거절되고, 대기 중이거나 승인된 항목은 무효가 됩니다. 열린 문서 초안은 취소됩니다. 이 봇의 예약은 실행되지 않습니다. 그룹방은 지금 이 봇 차례인 곳만 멈춥니다."
    }

    public static func botSubjectKo(_ botName: String) -> String {
        let name = botName.trimmingCharacters(in: .whitespacesAndNewlines)
        if name.isEmpty { return "봇" }
        return name.hasSuffix("봇") ? name : "\(name) 봇"
    }
    public static let conversationsTitle = "대화"
    public static let createRoomTitle = "새 그룹 대화"
    public static let editRoomMembersTitle = "구성원 편집"

    public static func deliverableActionLabelKo(_ receipt: DeliverableReceipt) -> String {
        let normalizedType = receipt.type.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let isCodingDeliverable = normalizedType.contains("patch")
            || normalizedType.contains("pr")
            || normalizedType.contains("diff")
            || normalizedType.contains("code")
        if !isCodingDeliverable {
            return openReportLabel
        }
        let missingGitSha = receipt.gitSha == nil
            || receipt.unverifiedChecks.contains { $0.lowercased().contains("no_git_sha") }
        if missingGitSha || receipt.sealedSha256 == nil {
            return awaitingVerificationLabel
        }
        return verifiedCompleteLabel
    }

    public static var primaryLabelInventory: [String] {
        var labels: [String] = [
            noProjectTitle,
            confirmationsTitle,
            projectsTitle,
            botsTitle,
            projectWorkPrSectionTitle,
            homeAssistantName,
            verifiedCompleteLabel,
            readyToMergeLabel,
            awaitingVerificationLabel,
            openReportLabel,
            needsConfirmationLabel,
            diagnosticsSectionTitle
        ]
        labels.append(contentsOf: AppTab.allCases.map(\.title))
        labels.append(contentsOf: CardState.allCases.map(\.localizedLabelKo))
        labels.append(contentsOf: BotCharacterState.allCases.map(\.localizedLabelKo))
        labels.append(contentsOf: ActionClass.allCases.map(\.localizedLabelKo))
        labels.append(contentsOf: WaitingKind.allCases.map(\.labelKo))
        labels.append(contentsOf: WaitingKind.allCases.map(\.filterLabelKo))
        labels.append(contentsOf: ApprovalMode.allCases.map(\.labelKo))
        labels.append(contentsOf: AfExitCode.allCases.map(\.summaryKo))
        labels.append(contentsOf: MobileScope.allCases.map(\.localizedLabelKo))
        labels.append(contentsOf: [
            "desktop_owner_required",
            "biometric_verification_required",
            "mobile_readonly",
            "policy_epoch_stale",
            "approval_expired",
            "busy",
            "invalid_datetime",
            "run_state_not_waiting_human_wall"
        ].map { refusalMessageKo(code: $0, fallback: "") })
        labels.append(contentsOf: [
            "general", "coding", "codebase-gardener", "codebase_gardener", "research", "ops", "finance", "pm", "orchestrator"
        ].map(botRoleLabelKo))
        labels.append(contentsOf: [
            "approval", "pr_review", "run_failed", "attach_failed", "attach_stalled", "cleanup_failed", "question", "conflict", "spec_approval", "info"
        ].compactMap(boardKindLabelKo))
        labels.append(contentsOf: [
            noProjectTitle,
            globalHaltLabel,
            pauseThisBotLabel,
            resumeBotLabel,
            approveLabel,
            denyLabel,
            builtInBrowserTitle,
            botCatalogTitle,
            botCatalogDesktopOnlyNotice,
            scheduleDesktopOnlyNotice,
            connectorHealthTitle,
            connectorDesktopOnlyNotice,
            deleteBotConfirmTitle,
            deleteBotLabel,
            createRoomTitle,
            editRoomMembersTitle,
            BotBrowserWallAlert.canonicalTitleKo
        ])
        labels.append(contentsOf: BotBrowserStepKind.allCases.map(\.labelKo))
        labels.append(contentsOf: BotBrowserStepStatus.allCases.map(\.labelKo))
        labels.append(contentsOf: BotBrowserWallKind.allCases.map(\.labelKo))
        labels.append(contentsOf: WorkflowRunStatus.allCases.map(\.labelKo))
        labels.append(contentsOf: QaBlockedReason.allCases.flatMap { [$0.titleKo, $0.descriptionKo] })
        labels.append(contentsOf: DecisionCardCopy.allStaticLabels)
        return labels
    }
}
