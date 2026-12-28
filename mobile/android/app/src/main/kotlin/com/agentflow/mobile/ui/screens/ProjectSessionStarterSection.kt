package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowOpacity
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.StarterIssueConflictKind
import com.agentflow.mobile.core.model.StarterIssueForbiddenKind
import com.agentflow.mobile.core.model.StarterIssueItem
import com.agentflow.mobile.core.model.StarterIssueReasonKind
import com.agentflow.mobile.core.model.StarterIssueRef
import com.agentflow.mobile.core.model.StarterIssueRevalidationStatus
import com.agentflow.mobile.core.model.StarterIssuesStatus
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.starter.StarterDraftPreservationReason
import com.agentflow.mobile.domain.starter.StarterIssuesDraftPolicy
import com.agentflow.mobile.viewmodel.ProjectSessionStarterActions
import com.agentflow.mobile.viewmodel.ProjectSessionStarterUiState

@Immutable
internal data class StarterUsagePreset(
    val id: String,
    val title: String,
    val summary: String,
    val draftText: String,
)

internal object ProjectSessionStarterCopy {
    const val HEADING = "무엇을 도와드릴까요?"
    const val SUBHEADING = "카드를 고르면 초안이 채워져요. 내용을 바꾸고 직접 보내세요."
    const val ISSUES_HEADING = "이어서 확인하기"
    const val START_SHEET_ISSUES_HEADING = "연결할 이슈 (선택)"
    const val EXAMPLES_HEADING = "사용법과 예시"
    const val GUIDE_OPEN_LABEL = "사용법 보기"
    const val GUIDE_CLOSE_LABEL = "사용법 닫기"
    const val GUIDE_SUMMARY = "입력, 예시 선택, 수정, 보내기 순서를 바로 확인해요."
    const val HIDE_STARTERS_LABEL = "제안 숨기기"
    const val SHOW_STARTERS_LABEL = "사용법·예시 보기"
    const val COLLAPSED_HINT = "초안을 작성하거나 전송을 준비하는 동안 시작 카드를 접어 두었어요."
    const val ISSUE_VIEW_LABEL = "이슈 보기"
    const val ISSUE_DRAFT_LABEL = "이슈 질문 작성"
    const val DETAIL_TITLE = "연결된 이슈 상세 (읽기 전용)"
    const val DETAIL_OPEN_SESSION = "이전 대화로 이동"
    const val DETAIL_NO_SESSION = "이동할 이전 대화가 없어요."

    val GUIDE_STEPS: List<String> = listOf(
        "1. 입력: 할 일을 입력창에 직접 쓰거나 아래 예시 카드를 고르세요.",
        "2. 예시 선택: 카드를 눌러도 바로 전송되지 않고 초안만 채워져요.",
        "3. 수정: 채워진 초안을 원하는 대로 고치고 필요하면 파일을 첨부하세요.",
        "4. 보내기: 준비가 끝나면 보내기 버튼으로 작업을 시작해요.",
    )

    val USAGE_PRESETS: List<StarterUsagePreset> = listOf(
        StarterUsagePreset(
            id = "run_project",
            title = "이 프로젝트는 어떻게 실행해요?",
            summary = "실행 방법과 필요한 준비를 순서대로 정리하도록 초안을 채워요.",
            draftText = "프로젝트 실행 방법과 필요한 준비를 찾아서 순서대로 알려줘. 아직 실행하거나 파일을 바꾸지는 마.",
        ),
        StarterUsagePreset(
            id = "plan_change",
            title = "첫 변경을 계획하고 싶어요",
            summary = "수정할 위치와 확인할 테스트부터 제안받도록 초안을 채워요.",
            draftText = "수정할 위치와 확인할 테스트를 먼저 제안해 줘. 작업을 시작하기 전에 내 확인을 받아.",
        ),
        StarterUsagePreset(
            id = "recent_risks",
            title = "최근 변경과 주의점 점검",
            summary = "최근 변경에서 주의할 점과 확인할 검증을 정리하도록 초안을 채워요.",
            draftText = "최근 변경 사항에서 주의할 부분과 확인이 필요한 테스트를 알려줘. 아직 파일을 바꾸지는 마.",
        ),
    )

    val GENERAL_USAGE_PRESETS: List<StarterUsagePreset> = listOf(
        StarterUsagePreset(
            id = "run_project",
            title = "오늘 할 일을 같이 정리해 줘",
            summary = "우선순위와 다음 단계를 순서대로 정리하도록 초안을 채워요.",
            draftText = "오늘 처리할 일을 우선순위와 다음 단계로 정리해 줘. 먼저 확인할 내용을 질문해도 좋아.",
        ),
        StarterUsagePreset(
            id = "plan_change",
            title = "아이디어나 초안을 계획하고 싶어요",
            summary = "목표와 필요한 단계부터 제안받도록 초안을 채워요.",
            draftText = "진행하려는 작업의 목표와 필요한 단계를 먼저 제안해 줘. 시작하기 전에 내 확인을 받아.",
        ),
        StarterUsagePreset(
            id = "recent_risks",
            title = "최근 내용과 주의점 점검",
            summary = "놓치기 쉬운 점과 확인할 내용을 정리하도록 초안을 채워요.",
            draftText = "최근 대화나 작업에서 주의할 부분과 먼저 확인할 내용을 알려줘.",
        ),
    )

    fun usagePresets(isProjectless: Boolean): List<StarterUsagePreset> =
        if (isProjectless) GENERAL_USAGE_PRESETS else USAGE_PRESETS

    fun reasonLabel(reasonKind: StarterIssueReasonKind): String = when (reasonKind) {
        StarterIssueReasonKind.NEEDS_CONFIRMATION -> "확인 요청 있음"
        StarterIssueReasonKind.FAILED_WORK -> "이전 작업 실패"
        StarterIssueReasonKind.LINKED_OPEN -> "지난 작업과 연결됨"
    }

    fun reasonTone(reasonKind: StarterIssueReasonKind): StatusTone = when (reasonKind) {
        StarterIssueReasonKind.NEEDS_CONFIRMATION -> StatusTone.NEEDS
        StarterIssueReasonKind.FAILED_WORK -> StatusTone.FAILED
        StarterIssueReasonKind.LINKED_OPEN -> StatusTone.RUNNING
    }

    fun preservationNotice(reason: StarterDraftPreservationReason): String = when (reason) {
        StarterDraftPreservationReason.NON_EMPTY_DRAFT ->
            "이미 작성 중인 초안이 있어 덮어쓰지 않았습니다."
        StarterDraftPreservationReason.HAS_ATTACHMENTS ->
            "첨부 파일이 있어 기존 초안 구성을 그대로 유지했습니다."
        StarterDraftPreservationReason.IME_COMPOSING ->
            "글자를 입력하는 중이라 초안을 덮어쓰지 않았습니다."
        StarterDraftPreservationReason.CONFLICT_ACTIVE ->
            "충돌 상태를 먼저 확인해 주세요. 기존 초안은 유지했습니다."
        StarterDraftPreservationReason.SENDING_IN_PROGRESS ->
            "전송 중에는 예시 초안을 적용할 수 없습니다."
        StarterDraftPreservationReason.RESTORING_IN_PROGRESS ->
            "대화 기록을 불러오는 중입니다. 잠시 후 다시 시도해 주세요."
        StarterDraftPreservationReason.MISSING_ACTIVE_PROJECT,
        StarterDraftPreservationReason.PROJECT_MISMATCH,
        -> "프로젝트 정보가 일치하지 않아 초안을 변경하지 않았습니다."
        StarterDraftPreservationReason.INVALID_ISSUE_NUMBER,
        StarterDraftPreservationReason.INVALID_REPO,
        StarterDraftPreservationReason.BLANK_EXAMPLE,
        -> "선택한 항목의 정보가 유효하지 않아 초안을 채우지 않았습니다."
    }

    fun listStatusNotice(
        status: StarterIssuesStatus,
        forbiddenKind: StarterIssueForbiddenKind?,
        conflictKind: StarterIssueConflictKind?,
    ): Pair<String, NoticeTone> = when (status) {
        StarterIssuesStatus.OK ->
            "이전 작업에 연결된 열린 이슈가 없어요. 아래 사용법과 예시로 새 대화를 시작해 보세요." to NoticeTone.INFO
        StarterIssuesStatus.UNSUPPORTED ->
            "현재 서버는 이전 작업 연결 이슈 추천을 지원하지 않아요. 사용법과 예시로 바로 시작할 수 있어요." to NoticeTone.INFO
        StarterIssuesStatus.UNLINKED ->
            "연결된 GitHub 저장소가 없어 사용법과 예시로 시작할 수 있어요." to NoticeTone.INFO
        StarterIssuesStatus.NEVER_SYNCED ->
            "아직 GitHub 이슈를 동기화하지 않아 연결 이슈를 불러오지 않았어요. 사용법과 예시로 바로 시작할 수 있어요." to NoticeTone.INFO
        StarterIssuesStatus.STALE ->
            "GitHub 이슈 동기화 시각이 오래되어 추천을 잠시 숨겼어요. 사용법과 예시로 바로 시작할 수 있어요." to NoticeTone.WARN
        StarterIssuesStatus.SYNC_FAILED ->
            "최근 GitHub 동기화에 실패해 연결 이슈를 표시하지 않았어요. 사용법과 예시로 바로 시작할 수 있어요." to NoticeTone.WARN
        StarterIssuesStatus.NOT_FOUND ->
            "이 프로젝트의 이슈 목록을 찾지 못했어요. 사용법과 예시는 그대로 이용할 수 있어요." to NoticeTone.INFO
        StarterIssuesStatus.OFFLINE ->
            "오프라인 상태여서 연결 이슈를 확인할 수 없어요. 사용법은 계속 읽을 수 있어요." to NoticeTone.INFO
        StarterIssuesStatus.UNAUTHORIZED ->
            "기기 인증이 만료되어 연결 이슈를 숨겼어요. 사용법은 계속 읽을 수 있어요." to NoticeTone.WARN
        StarterIssuesStatus.FORBIDDEN -> when (forbiddenKind) {
            StarterIssueForbiddenKind.PROJECT_FORBIDDEN ->
                "이 프로젝트의 이슈 추천을 조회할 권한이 없어요. 사용법은 계속 읽을 수 있어요." to NoticeTone.WARN
            StarterIssueForbiddenKind.QA_NODE_FORBIDDEN ->
                "현재 노드 정책으로 이슈 추천을 불러올 수 없어요. 사용법은 계속 읽을 수 있어요." to NoticeTone.WARN
            StarterIssueForbiddenKind.READONLY_SCOPE,
            StarterIssueForbiddenKind.OTHER,
            null,
            -> "권한 제한으로 이슈 추천을 불러올 수 없어요. 사용법은 계속 읽을 수 있어요." to NoticeTone.WARN
        }
        StarterIssuesStatus.CONFLICT -> when (conflictKind) {
            StarterIssueConflictKind.ESTOP_ACTIVE ->
                "전체 정지 상태여서 연결 이슈 조회가 제한돼 있어요. 사용법은 계속 읽을 수 있어요." to NoticeTone.WARN
            StarterIssueConflictKind.HOST_BOOT_HOLD,
            StarterIssueConflictKind.QUARANTINE,
            StarterIssueConflictKind.ADOPTING,
            -> "호스트 점검 중이어서 연결 이슈 조회가 제한돼 있어요. 사용법은 계속 읽을 수 있어요." to NoticeTone.WARN
            StarterIssueConflictKind.OTHER,
            null,
            -> "호스트 상태 충돌로 연결 이슈를 불러오지 못했어요. 사용법은 계속 읽을 수 있어요." to NoticeTone.WARN
        }
    }

    fun sendBlockedMessage(
        status: StarterIssueRevalidationStatus,
        conflictKind: StarterIssueConflictKind?,
        forbiddenKind: StarterIssueForbiddenKind?,
    ): String = when (status) {
        StarterIssueRevalidationStatus.OK ->
            "이슈 확인을 마쳤어요."
        StarterIssueRevalidationStatus.CLOSED ->
            "선택한 이슈가 이미 닫혔어요. 작성한 초안과 첨부는 유지했으니 내용을 고치거나 이슈 연결을 해제해 주세요."
        StarterIssueRevalidationStatus.REPO_MISMATCH ->
            "현재 프로젝트 저장소와 선택한 이슈의 저장소가 달라 전송을 멈췄어요. 초안은 그대로 유지했어요."
        StarterIssueRevalidationStatus.STALE ->
            "GitHub 동기화 정보가 만료돼 전송을 멈췄어요. 동기화 후 다시 시도하거나 이슈 연결을 해제해 주세요."
        StarterIssueRevalidationStatus.NOT_LINKED ->
            "이전 작업과의 연결 근거가 확인되지 않아 전송을 멈췄어요. 초안과 첨부는 유지했어요."
        StarterIssueRevalidationStatus.NOT_FOUND ->
            "선택한 이슈를 현재 목록에서 찾을 수 없어 전송을 멈췄어요. 초안과 첨부는 유지했어요."
        StarterIssueRevalidationStatus.SYNC_FAILED ->
            "최근 GitHub 동기화에 실패해 이슈 상태를 확인할 수 없어요. 초안과 첨부는 유지했어요."
        StarterIssueRevalidationStatus.NEVER_SYNCED ->
            "이 프로젝트의 GitHub 이슈가 아직 동기화되지 않았어요. 초안과 첨부는 유지했어요."
        StarterIssueRevalidationStatus.UNLINKED ->
            "연결된 GitHub 저장소가 없어 이슈 재검증을 진행할 수 없어요. 초안은 유지했어요."
        StarterIssueRevalidationStatus.OFFLINE ->
            "오프라인 상태여서 보내기 직전 이슈를 재확인할 수 없어요. 연결 복구 후 다시 보내거나 연결을 해제해 주세요."
        StarterIssueRevalidationStatus.UNSUPPORTED ->
            "연결된 서버가 이슈 재검증을 지원하지 않아 전송을 멈췄어요. 이슈 연결을 해제하면 일반 메시지로 보낼 수 있어요."
        StarterIssueRevalidationStatus.UNAUTHORIZED ->
            "기기 인증이 만료돼 전송을 멈췄어요. 다시 연결한 뒤 초안을 이어서 보낼 수 있어요."
        StarterIssueRevalidationStatus.FORBIDDEN -> when (forbiddenKind) {
            StarterIssueForbiddenKind.READONLY_SCOPE ->
                "보기만 권한에서는 이슈 질문 전송을 시작할 수 없어요. 초안은 그대로 유지했어요."
            else ->
                "권한 정책으로 이슈 질문 전송을 멈췄어요. 초안과 첨부는 그대로 유지했어요."
        }
        StarterIssueRevalidationStatus.CONFLICT -> when (conflictKind) {
            StarterIssueConflictKind.ESTOP_ACTIVE ->
                "전체 정지 상태여서 전송을 멈췄어요. 초안과 첨부는 그대로 유지했어요."
            StarterIssueConflictKind.HOST_BOOT_HOLD,
            StarterIssueConflictKind.QUARANTINE,
            StarterIssueConflictKind.ADOPTING,
            -> "호스트 점검 중이어서 전송을 멈췄어요. 초안과 첨부는 그대로 유지했어요."
            StarterIssueConflictKind.OTHER,
            null,
            -> "호스트 상태 충돌로 전송을 멈췄어요. 초안과 첨부는 그대로 유지했어요."
        }
    }

    fun startSheetListStatusNotice(
        status: StarterIssuesStatus,
        forbiddenKind: StarterIssueForbiddenKind?,
        conflictKind: StarterIssueConflictKind?,
    ): Pair<String, NoticeTone> = when (status) {
        StarterIssuesStatus.OK ->
            "연결할 추천 이슈가 없어요. 제목을 입력해 새 대화를 열 수 있어요." to NoticeTone.INFO
        StarterIssuesStatus.UNSUPPORTED ->
            "현재 서버는 추천 이슈 조회를 지원하지 않아요. 제목만 입력해 새 대화를 열 수 있어요." to NoticeTone.INFO
        StarterIssuesStatus.UNLINKED ->
            "연결된 GitHub 저장소가 없어 이슈를 선택할 수 없어요. 제목만 입력해 새 대화를 열 수 있어요." to NoticeTone.INFO
        StarterIssuesStatus.NEVER_SYNCED ->
            "아직 GitHub 이슈를 동기화하지 않았어요. 제목만 입력해 새 대화를 열 수 있어요." to NoticeTone.INFO
        StarterIssuesStatus.STALE ->
            "GitHub 이슈 동기화 시각이 오래되어 목록을 숨겼어요. 다시 확인하거나 제목만 입력해 새 대화를 열 수 있어요." to NoticeTone.WARN
        StarterIssuesStatus.SYNC_FAILED ->
            "최근 GitHub 동기화에 실패해 이슈 목록을 불러오지 못했어요. 다시 확인하거나 제목만 입력해 새 대화를 열 수 있어요." to NoticeTone.WARN
        StarterIssuesStatus.NOT_FOUND ->
            "이 프로젝트의 이슈 목록을 찾지 못했어요. 제목만 입력해 새 대화를 열 수 있어요." to NoticeTone.INFO
        StarterIssuesStatus.OFFLINE ->
            "오프라인 상태여서 이슈 목록을 확인할 수 없어요. 연결 후 다시 확인해 주세요." to NoticeTone.INFO
        StarterIssuesStatus.UNAUTHORIZED ->
            "기기 인증이 만료되어 이슈 목록을 숨겼어요. 다시 연결해 주세요." to NoticeTone.WARN
        StarterIssuesStatus.FORBIDDEN -> when (forbiddenKind) {
            StarterIssueForbiddenKind.PROJECT_FORBIDDEN ->
                "이 프로젝트의 이슈 목록을 조회할 권한이 없어요. 제목만 입력해 새 대화를 열 수 있어요." to NoticeTone.WARN
            StarterIssueForbiddenKind.QA_NODE_FORBIDDEN ->
                "현재 노드 정책으로 이슈 목록을 불러올 수 없어요. 제목만 입력해 새 대화를 열 수 있어요." to NoticeTone.WARN
            StarterIssueForbiddenKind.READONLY_SCOPE,
            StarterIssueForbiddenKind.OTHER,
            null,
            -> "권한 제한으로 이슈 목록을 불러올 수 없어요." to NoticeTone.WARN
        }
        StarterIssuesStatus.CONFLICT -> when (conflictKind) {
            StarterIssueConflictKind.ESTOP_ACTIVE ->
                "전체 정지 상태여서 이슈 조회가 제한돼 있어요." to NoticeTone.WARN
            StarterIssueConflictKind.HOST_BOOT_HOLD,
            StarterIssueConflictKind.QUARANTINE,
            StarterIssueConflictKind.ADOPTING,
            -> "호스트 점검 중이어서 이슈 조회가 제한돼 있어요." to NoticeTone.WARN
            StarterIssueConflictKind.OTHER,
            null,
            -> "호스트 상태 충돌로 이슈 목록을 불러오지 못했어요." to NoticeTone.WARN
        }
    }

    fun startSheetBlockedMessage(
        status: StarterIssueRevalidationStatus,
        conflictKind: StarterIssueConflictKind?,
        forbiddenKind: StarterIssueForbiddenKind?,
    ): String = when (status) {
        StarterIssueRevalidationStatus.OK ->
            "이슈 연결 확인을 마쳤어요."
        StarterIssueRevalidationStatus.CLOSED ->
            "선택한 이슈가 이미 닫혀 새 대화를 열지 않았어요. 이슈 연결을 해제하면 일반 대화로 열 수 있어요."
        StarterIssueRevalidationStatus.REPO_MISMATCH ->
            "현재 프로젝트 저장소와 선택한 이슈의 저장소가 달라 새 대화를 열지 않았어요. 이슈 연결을 해제해 주세요."
        StarterIssueRevalidationStatus.STALE ->
            "GitHub 동기화 정보가 만료돼 새 대화를 열지 않았어요. 다시 확인하거나 이슈 연결을 해제해 주세요."
        StarterIssueRevalidationStatus.NOT_LINKED ->
            "이전 작업과의 연결 근거가 확인되지 않아 새 대화를 열지 않았어요. 이슈 연결을 해제해 주세요."
        StarterIssueRevalidationStatus.NOT_FOUND ->
            "선택한 이슈를 현재 목록에서 찾을 수 없어 새 대화를 열지 않았어요. 이슈 연결을 해제해 주세요."
        StarterIssueRevalidationStatus.SYNC_FAILED ->
            "최근 GitHub 동기화에 실패해 이슈 상태를 확인할 수 없어요. 이슈 연결을 해제하면 일반 대화로 열 수 있어요."
        StarterIssueRevalidationStatus.NEVER_SYNCED ->
            "이 프로젝트의 GitHub 이슈가 아직 동기화되지 않아 새 대화를 열지 않았어요."
        StarterIssueRevalidationStatus.UNLINKED ->
            "연결된 GitHub 저장소가 없어 이슈를 확인할 수 없어요. 이슈 연결을 해제해 주세요."
        StarterIssueRevalidationStatus.OFFLINE ->
            "오프라인 상태여서 이슈를 재확인할 수 없어요. 연결 복구 후 다시 시도하거나 연결을 해제해 주세요."
        StarterIssueRevalidationStatus.UNSUPPORTED ->
            "연결된 서버가 이슈 재검증을 지원하지 않아 새 대화를 열지 않았어요. 이슈 연결을 해제하면 일반 대화로 열 수 있어요."
        StarterIssueRevalidationStatus.UNAUTHORIZED ->
            "기기 인증이 만료돼 새 대화를 열지 않았어요. 다시 연결해 주세요."
        StarterIssueRevalidationStatus.FORBIDDEN -> when (forbiddenKind) {
            StarterIssueForbiddenKind.READONLY_SCOPE ->
                "보기만 권한에서는 새 대화를 열 수 없어요."
            else ->
                "권한 정책으로 이슈를 연결한 새 대화를 열 수 없어요."
        }
        StarterIssueRevalidationStatus.CONFLICT -> when (conflictKind) {
            StarterIssueConflictKind.ESTOP_ACTIVE ->
                "전체 정지 상태여서 새 대화를 열지 않았어요."
            StarterIssueConflictKind.HOST_BOOT_HOLD,
            StarterIssueConflictKind.QUARANTINE,
            StarterIssueConflictKind.ADOPTING,
            -> "호스트 점검 중이어서 새 대화를 열지 않았어요."
            StarterIssueConflictKind.OTHER,
            null,
            -> "호스트 상태 충돌로 새 대화를 열지 않았어요."
        }
    }
}

@Composable
internal fun ProjectSessionStarterSection(
    sessionId: String,
    projectName: String,
    starter: ProjectSessionStarterUiState,
    hasActiveDraftOrAttachment: Boolean,
    isSending: Boolean,
    lockReason: ProjectSessionComposerLockReason?,
    isOffline: Boolean,
    authExpired: Boolean,
    actions: ProjectSessionStarterActions,
    isProjectless: Boolean = false,
    onOpenExistingSession: ((sessionId: String, title: String) -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val canFillDraft = lockReason == null && !isSending && !starter.isRevalidatingForSend
    val autoCollapsed = hasActiveDraftOrAttachment || starter.isImeComposing || isSending || starter.isRevalidatingForSend
    val withholdIssues = authExpired || isOffline || lockReason == ProjectSessionComposerLockReason.AUTH_EXPIRED

    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("project_session_starter_root"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        if (starter.isHidden) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = ProjectSessionStarterCopy.HEADING,
                    style = MaterialTheme.typography.titleSmall,
                    color = tokens.fg2,
                )
                TextButton(
                    onClick = { actions.onSetHidden(false) },
                    modifier = Modifier
                        .heightIn(min = AgentFlowComponentSize.controlMd)
                        .testTag("starter_toggle_visibility"),
                ) {
                    Text(ProjectSessionStarterCopy.SHOW_STARTERS_LABEL)
                }
            }
            return
        }

        if (autoCollapsed) {
            DsCard(modifier = Modifier.fillMaxWidth().testTag("starter_collapsed_hint")) {
                Text(
                    text = ProjectSessionStarterCopy.COLLAPSED_HINT,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
            }
            return
        }

        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = ProjectSessionStarterCopy.HEADING,
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                    modifier = Modifier
                        .weight(1f)
                        .semantics { heading() }
                        .testTag("starter_heading"),
                )
                TextButton(
                    onClick = { actions.onSetHidden(true) },
                    modifier = Modifier
                        .heightIn(min = AgentFlowComponentSize.controlMd)
                        .testTag("starter_toggle_visibility"),
                ) {
                    Text(ProjectSessionStarterCopy.HIDE_STARTERS_LABEL)
                }
            }
            Text(
                text = ProjectSessionStarterCopy.SUBHEADING,
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg2,
                modifier = Modifier.testTag("starter_subtitle"),
            )
        }

        StarterIssuesBlock(
            starter = starter,
            canFillDraft = canFillDraft,
            withholdIssues = withholdIssues,
            authExpired = authExpired || lockReason == ProjectSessionComposerLockReason.AUTH_EXPIRED,
            isOffline = isOffline,
            actions = actions,
        )

        StarterUsageExamplesBlock(
            isGuideOpen = starter.isGuideOpen,
            canFillDraft = canFillDraft,
            lockReason = lockReason,
            isProjectless = isProjectless,
            actions = actions,
        )
    }

    val activeDetail = starter.detailIssue
    if (activeDetail != null && !withholdIssues) {
        val targetExistingSessionId = activeDetail.latestSessionId
            ?.trim()
            ?.takeIf { it.isNotEmpty() && it != sessionId }
        StarterIssueDetailSheet(
            item = activeDetail,
            projectName = projectName,
            canFillDraft = canFillDraft,
            onDismiss = { actions.onOpenIssueDetail(null) },
            onFillDraft = { actions.onSelectIssueForDraft(activeDetail) },
            onOpenLatestSession = if (targetExistingSessionId != null && onOpenExistingSession != null) {
                {
                    actions.onOpenIssueDetail(null)
                    onOpenExistingSession(
                        targetExistingSessionId,
                        projectName.ifBlank { activeDetail.latestSessionTitle ?: "프로젝트 대화" },
                    )
                }
            } else {
                null
            },
        )
    }
}

@Composable
private fun StarterIssuesBlock(
    starter: ProjectSessionStarterUiState,
    canFillDraft: Boolean,
    withholdIssues: Boolean,
    authExpired: Boolean,
    isOffline: Boolean,
    actions: ProjectSessionStarterActions,
) {
    val tokens = AgentFlowTokens.colors
    when {
        authExpired -> {
            NoticeBox(
                title = ProjectSessionStarterCopy.ISSUES_HEADING,
                body = ProjectSessionStarterCopy.listStatusNotice(
                    status = StarterIssuesStatus.UNAUTHORIZED,
                    forbiddenKind = null,
                    conflictKind = null,
                ).first,
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("starter_issues_auth_locked"),
            )
        }
        isOffline -> {
            NoticeBox(
                title = ProjectSessionStarterCopy.ISSUES_HEADING,
                body = ProjectSessionStarterCopy.listStatusNotice(
                    status = StarterIssuesStatus.OFFLINE,
                    forbiddenKind = null,
                    conflictKind = null,
                ).first,
                tone = NoticeTone.INFO,
                modifier = Modifier.testTag("starter_issues_offline"),
            )
        }
        starter.isLoading -> {
            DsCard(modifier = Modifier.fillMaxWidth().testTag("starter_issues_loading")) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                        strokeWidth = AgentFlowBorder.thick,
                        color = tokens.running,
                    )
                    Text(
                        text = "이어서 확인할 이슈를 확인하는 중…",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
            }
        }
        !withholdIssues && starter.status == StarterIssuesStatus.OK && starter.items.isNotEmpty() -> {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("starter_issues_section"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Text(
                    text = ProjectSessionStarterCopy.ISSUES_HEADING,
                    style = MaterialTheme.typography.labelLarge,
                    color = tokens.fg3,
                    modifier = Modifier.semantics { heading() },
                )
                starter.items.forEach { item ->
                    val isSelected = starter.selectedIssueRef?.let { ref ->
                        ref.number == item.number && ref.repo.equals(item.repo, ignoreCase = true)
                    } == true
                    StarterIssueCard(
                        item = item,
                        isSelected = isSelected,
                        canFillDraft = canFillDraft,
                        onOpenDetail = { actions.onOpenIssueDetail(item) },
                        onFillDraft = { actions.onSelectIssueForDraft(item) },
                    )
                }
            }
        }
        starter.status != null -> {
            val (message, tone) = ProjectSessionStarterCopy.listStatusNotice(
                status = starter.status,
                forbiddenKind = starter.forbiddenKind,
                conflictKind = starter.conflictKind,
            )
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                NoticeBox(
                    title = ProjectSessionStarterCopy.ISSUES_HEADING,
                    body = message,
                    tone = tone,
                    modifier = Modifier.testTag("starter_issues_status_notice"),
                )
                if (starter.status == StarterIssuesStatus.SYNC_FAILED || starter.status == StarterIssuesStatus.STALE) {
                    SecondaryActionButton(
                        label = "이슈 다시 확인",
                        onClick = actions.onRefreshIssues,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("starter_issues_retry_btn"),
                    )
                }
            }
        }
    }
}

@Composable
private fun StarterIssueCard(
    item: StarterIssueItem,
    isSelected: Boolean,
    canFillDraft: Boolean,
    onOpenDetail: () -> Unit,
    onFillDraft: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val safeTitle = StarterIssuesDraftPolicy.sanitizePlainTitle(item.title)
    DsCard(
        selected = isSelected,
        modifier = Modifier
            .fillMaxWidth()
            .testTag("starter_issue_card_${item.number}"),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            StatusPill(
                text = ProjectSessionStarterCopy.reasonLabel(item.reasonKind),
                tone = ProjectSessionStarterCopy.reasonTone(item.reasonKind),
            )
            MonoTag("#${item.number}")
            Spacer(modifier = Modifier.weight(1f))
            if (isSelected) {
                StatusPill(text = "초안 선택됨", tone = StatusTone.DONE)
            }
        }
        Text(
            text = safeTitle,
            style = MaterialTheme.typography.titleSmall,
            color = tokens.fg,
            maxLines = if (LocalDensity.current.fontScale > 1f) Int.MAX_VALUE else 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.testTag("starter_issue_title_${item.number}"),
        )
        val metaParts = buildList {
            item.latestSessionTitle?.trim()?.takeIf { it.isNotEmpty() }?.let { add("최근 대화: $it") }
            item.lastActivityAt.trim().takeIf { it.isNotEmpty() }?.let { add(it) }
        }
        if (metaParts.isNotEmpty()) {
            Text(
                text = metaParts.joinToString(" · "),
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        val viewButton: @Composable (Modifier) -> Unit = { buttonModifier ->
            SecondaryActionButton(
                label = ProjectSessionStarterCopy.ISSUE_VIEW_LABEL,
                onClick = onOpenDetail,
                modifier = buttonModifier
                    .semantics {
                        contentDescription = "#${item.number} ${ProjectSessionStarterCopy.ISSUE_VIEW_LABEL}"
                    }
                    .testTag("starter_issue_view_${item.number}"),
            )
        }
        val draftButton: @Composable (Modifier) -> Unit = { buttonModifier ->
            PrimaryActionButton(
                label = ProjectSessionStarterCopy.ISSUE_DRAFT_LABEL,
                onClick = onFillDraft,
                enabled = canFillDraft,
                modifier = buttonModifier
                    .semantics {
                        contentDescription = "#${item.number} ${ProjectSessionStarterCopy.ISSUE_DRAFT_LABEL}"
                    }
                    .testTag("starter_issue_draft_${item.number}"),
            )
        }
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            if (maxWidth < AgentFlowComponentSize.controlMd * 6 * LocalDensity.current.fontScale) {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    viewButton(Modifier.fillMaxWidth())
                    draftButton(Modifier.fillMaxWidth())
                }
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    viewButton(Modifier.weight(1f))
                    draftButton(Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
private fun StarterUsageExamplesBlock(
    isGuideOpen: Boolean,
    canFillDraft: Boolean,
    lockReason: ProjectSessionComposerLockReason?,
    isProjectless: Boolean,
    actions: ProjectSessionStarterActions,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("starter_examples_section"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Text(
            text = ProjectSessionStarterCopy.EXAMPLES_HEADING,
            style = MaterialTheme.typography.labelLarge,
            color = tokens.fg3,
            modifier = Modifier.semantics { heading() },
        )

        val guideShape = RoundedCornerShape(AgentFlowRadius.xl)
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(guideShape)
                .background(tokens.lift, guideShape)
                .testTag("starter_guide_card"),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = AgentFlowComponentSize.controlLg)
                    .clickable(role = Role.Button) { actions.onToggleGuide(!isGuideOpen) }
                    .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s3u)
                    .testTag("starter_guide_toggle"),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                ) {
                    Text(
                        text = if (isGuideOpen) {
                            ProjectSessionStarterCopy.GUIDE_CLOSE_LABEL
                        } else {
                            ProjectSessionStarterCopy.GUIDE_OPEN_LABEL
                        },
                        style = MaterialTheme.typography.titleSmall,
                        color = tokens.fg,
                    )
                    Text(
                        text = ProjectSessionStarterCopy.GUIDE_SUMMARY,
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
                Icon(
                    imageVector = if (isGuideOpen) DsIcons.ChevronUp else DsIcons.ChevronDown,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            }
            if (isGuideOpen) {
                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s3u)
                        .testTag("starter_guide_body"),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    ProjectSessionStarterCopy.GUIDE_STEPS.forEach { step ->
                        Text(
                            text = step,
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg2,
                        )
                    }
                    if (lockReason != null) {
                        Text(
                            text = projectSessionLockNoticeText(lockReason),
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg3,
                        )
                    }
                }
            }
        }

        ProjectSessionStarterCopy.usagePresets(isProjectless).forEach { preset ->
            StarterUsagePresetCard(
                preset = preset,
                enabled = canFillDraft,
                onSelect = { actions.onSelectUsageExample(preset.draftText) },
            )
        }
    }
}

@Composable
private fun StarterUsagePresetCard(
    preset: StarterUsagePreset,
    enabled: Boolean,
    onSelect: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val cardShape = RoundedCornerShape(AgentFlowRadius.xl)
    val baseModifier = Modifier
        .fillMaxWidth()
        .heightIn(min = AgentFlowComponentSize.controlLg)
        .clip(cardShape)
        .background(tokens.lift, cardShape)
        .alpha(if (enabled) 1f else AgentFlowOpacity.DISABLED)
        .testTag("starter_example_${preset.id}")
        .semantics {
            contentDescription = "${preset.title}. 입력창에 초안만 채웁니다. 전송하지 않습니다."
            if (!enabled) disabled()
        }
        .clickable(
            enabled = enabled,
            role = Role.Button,
            onClick = onSelect,
        )
        .padding(AgentFlowSpacing.s3_5u)

    Row(
        modifier = baseModifier,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            Text(
                text = preset.title,
                style = MaterialTheme.typography.titleSmall,
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = preset.summary,
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }
        Icon(
            imageVector = DsIcons.ArrowUpRight,
            contentDescription = null,
            tint = if (enabled) tokens.fg2 else tokens.fg4,
            modifier = Modifier.size(AgentFlowComponentSize.iconSm),
        )
    }
}

@Composable
internal fun SelectedStarterIssueBanner(
    ref: StarterIssueRef,
    onClear: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .testTag("starter_selected_issue_banner"),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
        ) {
            StatusPill(text = "#${ref.number} 이슈 연결됨", tone = StatusTone.RUNNING)
            Text(
                text = "보내기 직전에 열림·연결·권한 상태를 다시 확인해요.",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }
        TextButton(
            onClick = onClear,
            modifier = Modifier
                .heightIn(min = AgentFlowComponentSize.controlMd)
                .testTag("starter_clear_issue_btn"),
        ) {
            Text("연결 해제")
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun StarterIssueDetailSheet(
    item: StarterIssueItem,
    projectName: String,
    canFillDraft: Boolean,
    onDismiss: () -> Unit,
    onFillDraft: () -> Unit,
    onOpenLatestSession: (() -> Unit)?,
) {
    val tokens = AgentFlowTokens.colors
    val safeTitle = StarterIssuesDraftPolicy.sanitizePlainTitle(item.title)
    AgentFlowModalBottomSheet(onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u)
                .testTag("starter_issue_detail_sheet"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = ProjectSessionStarterCopy.DETAIL_TITLE,
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                    modifier = Modifier
                        .weight(1f)
                        .semantics { heading() },
                )
                MonoTag("#${item.number}")
            }

            DsCard(modifier = Modifier.fillMaxWidth()) {
                DetailMetadataRow(label = "프로젝트", value = projectName.ifBlank { "-" })
                DetailMetadataRow(label = "저장소", value = item.repo)
                DetailMetadataRow(
                    label = "추천 이유",
                    value = ProjectSessionStarterCopy.reasonLabel(item.reasonKind),
                )
                DetailMetadataRow(label = "연결된 대화", value = "${item.linkedSessionCount}건")
                if (item.lastActivityAt.isNotBlank()) {
                    DetailMetadataRow(label = "직전 확인", value = item.lastActivityAt)
                }
            }

            DsCard(modifier = Modifier.fillMaxWidth()) {
                Text(
                    text = "이슈 제목 (읽기 전용)",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
                Text(
                    text = safeTitle,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg,
                )
            }

            if (onOpenLatestSession != null) {
                SecondaryActionButton(
                    label = ProjectSessionStarterCopy.DETAIL_OPEN_SESSION,
                    onClick = onOpenLatestSession,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("starter_detail_open_session"),
                )
            } else {
                Text(
                    text = ProjectSessionStarterCopy.DETAIL_NO_SESSION,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
            }

            PrimaryActionButton(
                label = ProjectSessionStarterCopy.ISSUE_DRAFT_LABEL,
                onClick = onFillDraft,
                enabled = canFillDraft,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("starter_detail_fill_draft"),
            )

            SecondaryActionButton(
                label = "닫기",
                onClick = onDismiss,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("starter_detail_close"),
            )
        }
    }
}

@Composable
private fun DetailMetadataRow(label: String, value: String) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodySmall,
            color = tokens.fg3,
        )
        Text(
            text = value,
            style = MaterialTheme.typography.bodySmall,
            color = tokens.fg,
        )
    }
}
