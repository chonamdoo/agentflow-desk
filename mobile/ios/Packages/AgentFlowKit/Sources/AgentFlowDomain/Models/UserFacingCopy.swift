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
    public static let homeTitle = "홈"
    public static let confirmationsTitle = "확인"
    public static let projectsTitle = "프로젝트"
    public static let botsTitle = "봇"
    public static let projectWorkPrSectionTitle = "작업 · PR"
    public static let homeAssistantName = "AgentFlow 홈"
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
            return "코드 정원사"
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

    public static func roomStateLabelKo(_ rawState: String) -> String {
        switch rawState.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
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
            return rawState.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "활성" : rawState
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
        case "info":
            return "안내"
        default:
            return nil
        }
    }

    public static let runApprovalNeedsRunScreen = "이 작업은 여기서 승인하거나 거절할 수 없어요. 작업 화면에서 상태를 확인해 주세요."
    public static let runApprovalHasNoReject = "작업 승인에는 거절 명령이 없어요. 그만두려면 작업 화면에서 작업을 끝내 주세요."

    public static func refusalMessageKo(code: String, fallback: String) -> String {
        switch code {
        case "desktop_owner_required":
            return "이 요청은 데스크톱에서 직접 확인해야 합니다."
        case "action_unavailable":
            return "작업 상태가 바뀌어 실행하지 않았어요. 새 상태를 확인해 주세요."
        case "owner_approval_required":
            return "이 기기의 권한으로는 실행할 수 없어요."
        case "biometric_verification_required":
            return "모바일에서 승인하려면 Face ID 확인이 필요합니다."
        case "mobile_readonly", "mobile_scope_denied":
            return "보기 전용으로 연결된 기기에서는 승인하거나 거절할 수 없습니다."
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
        case "material_permission_denied", "project_forbidden", "readonly_forbidden",
             "material_unavailable", "material_version_mismatch",
             "material_recipient_mismatch", "material_request_mismatch":
            return MaterialSendRefusalKind.parse(code: code)?.userFacingMessageKo ?? fallback
        case "invalid_checklist_input", "checklist_conversation_mismatch", "checklist_approval_block_conflict":
            return BotResultChecklistRefusalKind.parse(code: code)?.userFacingMessageKo ?? fallback
        case "source_revision_mismatch", "source_item_not_found", "approval_revoked",
             "idempotency_key_conflict", "cross_scope_recall_forbidden",
             "recall_budget_exceeded", "recall_permission_denied", "recall_memory_not_found":
            return ConversationRecallPolicy.classifyCode(code, fallbackMessage: fallback).userFacingMessageKo
        case "capability_unavailable":
            let trimmed = fallback.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? "현재 서버에서 이 기능을 지원하지 않습니다." : trimmed
        default:
            let trimmed = fallback.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? "서버가 요청을 거절했습니다." : trimmed
        }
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
        return trimmed.isEmpty ? "요청을 처리하지 못했어요." : trimmed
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
            homeTitle,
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
            homeTitle,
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
