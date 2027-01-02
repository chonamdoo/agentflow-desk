package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.DsSwitch
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.TextAction
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.sheetScrollBarrier
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotControlPolicy
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ParsedScheduleDraft
import com.agentflow.mobile.core.model.RoutineWriteSpec
import com.agentflow.mobile.core.model.SchedulePreviewRequest
import com.agentflow.mobile.core.model.SchedulePreviewState
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.SchedulesUiState
import kotlinx.collections.immutable.ImmutableList

private const val FEATURE_COMPARE_DEEP_DRILL_PROMPT =
    "대상 저장소들의 최근 변경을 단순 이슈 목록으로 나열하지 말고, 실제로 새로 추가된 기능·UX·아키텍처 개선을 중심으로 비교 분석해 주세요.\n\n" +
        "1. 저장소별 새로 추가된 핵심 기능과 해결하려는 문제\n" +
        "2. 현재 Nara 구현과 비교한 기능·UX 격차\n" +
        "3. Nara에 반영해야 할 구체적 개선 제안 TOP 3 (도입 이유 · 예상 변경 파일/모듈 · 구현 단계 · 검증 기준)\n" +
        "4. 주의할 회귀·보안·운영 교훈"

private val supportedModes = listOf(
    "daily" to "매일",
    "weekdays" to "평일",
    "weekly" to "매주",
    "monthly" to "매월",
    "interval" to "간격",
    "custom" to "직접 cron",
)

private val weekdayChoices = listOf(
    1 to "월",
    2 to "화",
    3 to "수",
    4 to "목",
    5 to "금",
    6 to "토",
    0 to "일",
)

@Composable
fun SchedulesScreen(
    state: SchedulesUiState,
    bots: ImmutableList<BotSummary>,
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
    nowMs: Long,
    onRefresh: () -> Unit,
    onQuickInputChange: (String) -> Unit,
    onSelectQuickBot: (String) -> Unit,
    onSetQuickDeepDrill: (Boolean) -> Unit,
    onParseQuickInput: () -> Unit,
    onSubmitQuickCreate: (String) -> Unit,
    onCreateRoutine: (String, RoutineWriteSpec, () -> Unit) -> Unit,
    onUpdateRoutine: (String, String, RoutineWriteSpec, () -> Unit) -> Unit,
    onToggleRoutinePaused: (String, String, Boolean) -> Unit,
    onDeleteRoutine: (String, String) -> Unit,
    onRunRoutineNow: (String, String) -> Unit,
    onOpenBot: (String) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    onDeleteRoutineWithDone: ((String, String, () -> Unit) -> Unit)? = null,
    onRequestPreview: (SchedulePreviewRequest?, Boolean) -> Unit = { _, _ -> },
    onClearPreview: () -> Unit = {},
) {
    val tokens = AgentFlowTokens.colors
    val canManage = BotControlPolicy.canManageRoutines(scope, estopActive, hostMode)
    val canRunNow = BotControlPolicy.canRunRoutineNow(scope, estopActive, hostMode)
    val isOwner = MobileScope.isMobileOwner(scope)
    val defaultBotId = state.quickSelectedBotId.ifBlank { bots.firstOrNull()?.botId.orEmpty() }
    val manageBlockedReason = scheduleManageBlockedReason(scope, estopActive, hostMode)

    var showCreateSheet by remember { mutableStateOf(false) }
    var createSessionSeq by remember { mutableIntStateOf(0) }
    var createBotSnapshot by remember { mutableStateOf("") }
    var createTimezoneSnapshot by remember { mutableStateOf(SchedulePreview.deviceDefaultIanaTimezone().orEmpty()) }
    var selectedRoutineKey by remember { mutableStateOf<Pair<String, String>?>(null) }
    var editingRoutineSnapshot by remember { mutableStateOf<BotRoutineSummary?>(null) }
    var editSessionSeq by remember { mutableIntStateOf(0) }
    var editorErrorBaseline by remember { mutableIntStateOf(0) }
    var pendingDeleteKey by remember { mutableStateOf<Pair<String, String>?>(null) }
    var pendingRunKey by remember { mutableStateOf<Pair<String, String>?>(null) }
    var pendingPauseKey by remember { mutableStateOf<Pair<String, String>?>(null) }

    LaunchedEffect(state.hostKey) {
        showCreateSheet = false
        selectedRoutineKey = null
        editingRoutineSnapshot = null
        pendingDeleteKey = null
        pendingRunKey = null
        pendingPauseKey = null
        onClearPreview()
    }

    LaunchedEffect(showCreateSheet, selectedRoutineKey, editingRoutineSnapshot) {
        if (!showCreateSheet && selectedRoutineKey == null && editingRoutineSnapshot == null) {
            onClearPreview()
        }
    }

    val selectedRoutine = selectedRoutineKey?.let { (botId, routineId) ->
        state.routines.firstOrNull { it.botId == botId && it.routineId == routineId }
    }
    val editingRoutine = editingRoutineSnapshot
    val pendingDelete = pendingDeleteKey?.let { (botId, routineId) ->
        state.routines.firstOrNull { it.botId == botId && it.routineId == routineId }
    }
    val pendingRun = pendingRunKey?.let { (botId, routineId) ->
        state.routines.firstOrNull { it.botId == botId && it.routineId == routineId }
    }
    val pendingPause = pendingPauseKey?.let { (botId, routineId) ->
        state.routines.firstOrNull { it.botId == botId && it.routineId == routineId }
    }

    LaunchedEffect(state.routines, selectedRoutineKey) {
        if (selectedRoutineKey != null && selectedRoutine == null && !state.isLoading) {
            selectedRoutineKey = null
        }
    }

    LaunchedEffect(estopActive, hostMode, scope) {
        if (pendingPause != null && !BotControlPolicy.canToggleRoutine(scope, estopActive, hostMode, pendingPause.paused)) {
            pendingPauseKey = null
        }
        if (pendingRun != null && !canRunNow) {
            pendingRunKey = null
        }
        if (pendingDelete != null && !canManage) {
            pendingDeleteKey = null
        }
    }

    ScreenList(modifier = modifier.testTag("schedules-screen"), horizontalPadding = AgentFlowSpacing.s2u) {
        item(key = "back", contentType = "header") {
            BackHeader(
                onBack = onBack,
                trailing = {
                    Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        TextAction(label = "새로고침", onClick = onRefresh)
                        if (canManage && bots.isNotEmpty()) {
                            TextAction(
                                label = "+ 새 일정",
                                onClick = {
                                    editorErrorBaseline = state.editorErrorSeq
                                    createSessionSeq += 1
                                    createBotSnapshot = defaultBotId
                                    createTimezoneSnapshot = SchedulePreview.deviceDefaultIanaTimezone().orEmpty()
                                    showCreateSheet = true
                                },
                                modifier = Modifier.testTag("schedules-add-button"),
                            )
                        }
                    }
                },
            )
        }
        item(key = "title", contentType = "title") {
            val activeCount = state.routines.count { !it.paused }
            ScreenTitle(
                text = "예약 스케줄",
                subtitle = "활성 ${activeCount}건 · 전체 ${state.routines.size}건",
            )
        }
        if (!isOwner) {
            item(key = "readonly-permission", contentType = "notice") {
                NoticeBox(
                    title = "보기만 권한입니다",
                    body = "일정을 추가하거나 켜기·일시정지·편집·삭제할 수 없습니다. 상태만 확인할 수 있습니다.",
                    tone = NoticeTone.INFO,
                )
            }
        }
        if (estopActive) {
            item(key = "estop-banner", contentType = "notice") {
                NoticeBox(
                    title = "전체 봇 멈춤이 켜져 있습니다",
                    body = "전체 멈춤을 해제하기 전에는 일정을 추가하거나 상태를 변경할 수 없습니다.",
                    tone = NoticeTone.WARN,
                )
            }
        }
        if (hostMode == HostMode.BOOT_HOLD) {
            item(key = "boot-hold", contentType = "notice") {
                NoticeBox(
                    title = "재개 대기 중 예약 실행 보류",
                    body = "호스트를 재개하기 전에는 예약된 작업이 자동으로 실행되지 않습니다.",
                    tone = NoticeTone.WARN,
                )
            }
        } else if (hostMode.isRestricted) {
            item(key = "host-locked", contentType = "notice") {
                NoticeBox(
                    title = "현재 호스트 상태에서 일정을 바꿀 수 없습니다",
                    body = if (hostMode == HostMode.UNKNOWN) {
                        "호스트 상태를 확인할 수 없어 일정 변경이 잠겼습니다."
                    } else {
                        "호스트 점검이 끝난 뒤 다시 시도해 주세요."
                    },
                    tone = NoticeTone.WARN,
                )
            }
        }
        if (state.errorMessage != null) {
            item(key = "error", contentType = "notice") {
                NoticeBox(
                    title = "스케줄을 불러오지 못했습니다",
                    body = state.errorMessage,
                    tone = NoticeTone.WARN,
                )
            }
        }
        if (!state.isLoading && state.errorMessage == null) {
            item(key = "calendar", contentType = "calendar") {
                ScheduleCalendar(nowMs, state.timezone, state.upcoming)
            }
        }
        if (state.upcoming.isNotEmpty()) {
            item(key = "upcoming-label", contentType = "section") { SectionLabel("예정된 실행") }
            items(
                items = state.upcoming.take(8),
                key = { "up-${it.botId}-${it.routineId}-${it.scheduledAtEpochMs}" },
                contentType = { "upcoming-row" },
            ) { item ->
                val isRunning = item.status.equals("running", ignoreCase = true)
                DsCard(
                    onClick = {
                        val matched = state.routines.firstOrNull {
                            it.botId == item.botId && it.routineId == item.routineId
                        }
                        if (matched != null) {
                            selectedRoutineKey = matched.botId to matched.routineId
                        } else {
                            onOpenBot(item.botId)
                        }
                    },
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                        ) {
                            Text(item.title, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                            val timeLabel = if (isRunning) {
                                "${item.botName} · 실행 중"
                            } else {
                                val diffMin = ((item.scheduledAtEpochMs - nowMs) / 60_000L).coerceAtLeast(0)
                                "${item.botName} · ${UiFormat.clock(item.scheduledAtEpochMs)} (${diffMin}분 뒤)"
                            }
                            Text(timeLabel, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                        }
                        StatusPill(
                            text = if (isRunning) "실행 중" else "예정",
                            tone = if (isRunning) StatusTone.RUNNING else StatusTone.IDLE,
                        )
                    }
                }
            }
        }
        item(key = "all-routines-label", contentType = "section") { SectionLabel("전체 봇 스케줄") }
        item(key = "all-routines-hint", contentType = "notice") {
            Text(
                text = "목록은 상태만 표시합니다. 일정을 눌러 상세에서 켜기·일시정지·재개를 제어하세요.",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }
        if (state.routines.isEmpty() && !state.isLoading) {
            item(key = "empty-routines", contentType = "empty") {
                EmptyStateCard(
                    title = "등록된 스케줄이 없습니다",
                    body = "'+ 새 일정'을 눌러 제목, 담당 봇, 작업 지침, 반복 시각·시간대를 설정해 보세요.",
                    actionLabel = if (canManage && bots.isNotEmpty()) "새 일정 만들기" else "새로고침",
                    onAction = {
                        if (canManage && bots.isNotEmpty()) {
                            editorErrorBaseline = state.editorErrorSeq
                            createSessionSeq += 1
                            createBotSnapshot = defaultBotId
                            createTimezoneSnapshot = SchedulePreview.deviceDefaultIanaTimezone().orEmpty()
                            showCreateSheet = true
                        } else {
                            onRefresh()
                        }
                    },
                )
            }
        } else {
            items(
                items = state.routines,
                key = { "sched-rt-${it.botId}-${it.routineId}" },
                contentType = { "routine-card" },
            ) { routine ->
                val isBusy = routine.routineId in state.busyRoutineIds
                ScheduleRoutineCard(
                    routine = routine,
                    nowMs = nowMs,
                    showControls = false,
                    canToggle = false,
                    canManage = false,
                    canRunNow = false,
                    isBusy = isBusy,
                    onOpenBot = { selectedRoutineKey = routine.botId to routine.routineId },
                    onToggle = {},
                    onRunNow = {},
                    onEdit = {},
                    onDelete = {},
                )
            }
        }
    }

    selectedRoutine?.takeIf {
        editingRoutine == null && pendingRun == null && pendingPause == null && pendingDelete == null
    }?.let { routine ->
        val isBusy = routine.routineId in state.busyRoutineIds
        val canToggle = BotControlPolicy.canToggleRoutine(
            scope = scope,
            estopActive = estopActive,
            hostMode = hostMode,
            currentlyPaused = routine.paused,
        )
        val toggleBlockedReason = routineToggleBlockedReason(
            scope = scope,
            estopActive = estopActive,
            hostMode = hostMode,
            currentlyPaused = routine.paused,
        )
        RoutineDetailSheet(
            routine = routine,
            defaultTimezone = state.timezone,
            nowMs = nowMs,
            canToggle = canToggle,
            canManage = canManage,
            canRunNow = canRunNow,
            canPreview = isOwner,
            isBusy = isBusy,
            blockedReason = toggleBlockedReason,
            errorMessage = state.detailErrorMessage?.takeIf { state.detailErrorRoutineId == routine.routineId },
            previewState = state.previewState,
            onRequestPreview = onRequestPreview,
            onClearPreview = onClearPreview,
            onSwitchTimezoneRule = { nextRule ->
                val switchingToLocal = nextRule == "local"
                val canonicalTz = SchedulePreview.normalizeTimezone(routine.timezone)
                if (!switchingToLocal || SchedulePreview.isValidIanaTimezone(canonicalTz)) {
                    onUpdateRoutine(
                        routine.botId,
                        routine.routineId,
                        RoutineWriteSpec(
                            title = routine.title,
                            promptMd = routine.promptMd.orEmpty(),
                            timezone = if (switchingToLocal) canonicalTz else "",
                            timezoneRule = nextRule,
                            includePaused = false,
                            includeSchedule = false,
                            includeTimezone = switchingToLocal,
                            includeTimezoneRule = true,
                            includeDeepDrill = false,
                            includeMetadata = false,
                        ),
                    ) {}
                }
            },
            onOpenBot = {
                selectedRoutineKey = null
                onOpenBot(routine.botId)
            },
            onToggle = {
                if (routine.paused) {
                    onToggleRoutinePaused(routine.botId, routine.routineId, false)
                } else {
                    pendingPauseKey = routine.botId to routine.routineId
                }
            },
            onEdit = {
                editorErrorBaseline = state.editorErrorSeq
                editSessionSeq += 1
                editingRoutineSnapshot = routine
            },
            onRunNow = { pendingRunKey = routine.botId to routine.routineId },
            onDelete = { pendingDeleteKey = routine.botId to routine.routineId },
            onDismiss = { selectedRoutineKey = null },
        )
    }

    if (showCreateSheet) {
        val visibleEditorError = state.editorErrorMessage?.takeIf { state.editorErrorSeq > editorErrorBaseline }
        RoutineEditorSheet(
            titleLabel = "새 일정 만들기",
            bots = bots,
            initialBotId = createBotSnapshot,
            lockBot = false,
            initialRoutine = null,
            isSaving = state.isSavingEditor,
            defaultTimezone = createTimezoneSnapshot,
            nowMs = nowMs,
            canManage = canManage,
            canPreview = isOwner,
            previewState = state.previewState,
            onRequestPreview = onRequestPreview,
            onClearPreview = onClearPreview,
            permissionMessage = manageBlockedReason,
            errorMessage = visibleEditorError,
            quickInput = state.quickInput,
            isParsingQuickInput = state.isParsingQuickInput,
            parseErrorMessage = state.parseErrorMessage,
            parsedDraft = state.parsedDraft,
            parsedDraftVersion = state.parsedDraftVersion,
            onQuickInputChange = onQuickInputChange,
            onParseQuickInput = onParseQuickInput,
            sessionKey = "create-$createSessionSeq",
            onDismiss = {
                onClearPreview()
                showCreateSheet = false
            },
            onSubmit = { botId, spec ->
                onSelectQuickBot(botId)
                onCreateRoutine(
                    botId,
                    spec.copy(
                        paused = true,
                        timezoneRule = "local",
                        includeTimezoneRule = true,
                    ),
                ) {
                    onClearPreview()
                    showCreateSheet = false
                }
            },
        )
    }

    editingRoutine?.let { routine ->
        val visibleEditorError = state.editorErrorMessage?.takeIf { state.editorErrorSeq > editorErrorBaseline }
        RoutineEditorSheet(
            titleLabel = "일정 편집",
            bots = bots,
            initialBotId = routine.botId,
            lockBot = true,
            initialRoutine = routine,
            isSaving = state.isSavingEditor,
            defaultTimezone = state.timezone,
            nowMs = nowMs,
            canManage = canManage,
            canPreview = isOwner,
            previewState = state.previewState,
            onRequestPreview = onRequestPreview,
            onClearPreview = onClearPreview,
            permissionMessage = manageBlockedReason,
            errorMessage = visibleEditorError,
            sessionKey = "edit-$editSessionSeq-${routine.botId}-${routine.routineId}",
            onDismiss = {
                onClearPreview()
                editingRoutineSnapshot = null
            },
            onSubmit = { botId, spec ->
                onUpdateRoutine(botId, routine.routineId, spec.copy(includePaused = false)) {
                    onClearPreview()
                    editingRoutineSnapshot = null
                }
            },
        )
    }

    pendingPause?.let { target ->
        val spec = NaraAlertSpec(
            title = "이 일정 일시정지",
            body = "'${target.title}' 일정에만 적용합니다. 이미 시작한 실행과 다른 봇·일정의 상태는 바뀌지 않습니다.",
            confirmLabel = "일시정지",
            cancelLabel = "취소",
            onConfirm = {
                onToggleRoutinePaused(target.botId, target.routineId, true)
                pendingPauseKey = null
            },
            onDismiss = { pendingPauseKey = null },
        )
        NaraAlert(spec = spec, onConfirm = spec.onConfirm, onDismiss = spec.onDismiss)
    }

    pendingDelete?.let { target ->
        val spec = NaraAlertSpec(
            title = "스케줄 삭제",
            body = "'${target.title}' 스케줄을 삭제할까요? 다른 봇과 일정에는 영향을 주지 않습니다.",
            confirmLabel = "삭제",
            cancelLabel = "취소",
            onConfirm = {
                val closeDetail = {
                    if (selectedRoutineKey == (target.botId to target.routineId)) {
                        selectedRoutineKey = null
                    }
                }
                pendingDeleteKey = null
                if (onDeleteRoutineWithDone != null) {
                    onDeleteRoutineWithDone(target.botId, target.routineId, closeDetail)
                } else {
                    onDeleteRoutine(target.botId, target.routineId)
                    closeDetail()
                }
            },
            onDismiss = { pendingDeleteKey = null },
        )
        NaraAlert(spec = spec, onConfirm = spec.onConfirm, onDismiss = spec.onDismiss)
    }

    pendingRun?.let { target ->
        RoutinePreRunNoticeDialog(
            routine = target,
            onConfirm = {
                onRunRoutineNow(target.botId, target.routineId)
                pendingRunKey = null
            },
            onDismiss = { pendingRunKey = null },
        )
    }
}

internal fun scheduleManageBlockedReason(
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
): String? = when {
    !MobileScope.isMobileOwner(scope) -> "보기만 권한에서는 일정을 추가하거나 수정할 수 없습니다."
    estopActive -> "전체 봇 멈춤이 켜져 있어 일정을 변경할 수 없습니다. 입력한 초안은 유지됩니다."
    hostMode.isRestricted ->
        if (hostMode == HostMode.UNKNOWN) {
            "호스트 상태를 확인할 수 없어 일정을 변경할 수 없습니다. 입력한 초안은 유지됩니다."
        } else {
            "호스트 점검 중에는 일정을 변경할 수 없습니다. 입력한 초안은 유지됩니다."
        }
    else -> null
}

internal fun routineToggleBlockedReason(
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
    currentlyPaused: Boolean,
): String? = when {
    !MobileScope.isMobileOwner(scope) -> "보기만 권한에서는 일정 상태를 바꿀 수 없습니다."
    estopActive -> "전체 봇 멈춤 중에는 일정 상태를 바꿀 수 없습니다."
    hostMode.isRestricted ->
        if (hostMode == HostMode.UNKNOWN) {
            "호스트 상태를 확인할 수 없어 일정 상태를 바꿀 수 없습니다."
        } else {
            "호스트 점검 중에는 일정 상태를 바꿀 수 없습니다."
        }
    currentlyPaused && hostMode == HostMode.BOOT_HOLD ->
        "재개 대기 중에는 일시정지된 일정을 다시 켤 수 없습니다."
    else -> null
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun RoutineDetailSheet(
    routine: BotRoutineSummary,
    defaultTimezone: String,
    nowMs: Long,
    canToggle: Boolean,
    canManage: Boolean,
    canRunNow: Boolean,
    isBusy: Boolean,
    blockedReason: String?,
    errorMessage: String?,
    onOpenBot: () -> Unit,
    onToggle: () -> Unit,
    onEdit: () -> Unit,
    onRunNow: () -> Unit,
    onDelete: () -> Unit,
    onDismiss: () -> Unit,
    canPreview: Boolean = canManage,
    previewState: SchedulePreviewState = SchedulePreviewState(),
    onRequestPreview: (SchedulePreviewRequest?, Boolean) -> Unit = { _, _ -> },
    onClearPreview: () -> Unit = {},
    onSwitchTimezoneRule: ((String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val explicitTimezone = routine.timezone?.trim()?.takeIf { it.isNotEmpty() }
    val canonicalTimezone = explicitTimezone?.let(SchedulePreview::normalizeTimezone).orEmpty()
    var localSwitchError by remember(routine.routineId, routine.timezone, routine.timezoneRule) {
        mutableStateOf<String?>(null)
    }
    val modeKey = routine.scheduleMode?.trim().orEmpty()
    val isNonTimed = modeKey == "off" || modeKey == "first_chat"
    val isLocalRule = routine.isLocalTimezoneRule
    val resolvedPreviewZone = canonicalTimezone.takeIf {
        it.isNotEmpty() && if (isLocalRule) SchedulePreview.isValidIanaTimezone(it) else SchedulePreview.isValidTimezone(it)
    }
    val effectiveCron = SchedulePreview.resolveEffectiveCron(
        mode = modeKey,
        timeOfDay = routine.timeOfDay,
        daysOfWeek = routine.daysOfWeek,
        dayOfMonth = routine.dayOfMonth,
        cron = routine.cron,
    )
    val previewRequest = remember(
        routine.routineId,
        isNonTimed,
        isLocalRule,
        canPreview,
        resolvedPreviewZone,
        modeKey,
        routine.timeOfDay,
        routine.daysOfWeek,
        routine.dayOfMonth,
        routine.intervalMinutes,
        routine.intervalHours,
        effectiveCron,
    ) {
        if (isNonTimed || !isLocalRule || !canPreview || resolvedPreviewZone == null) {
            null
        } else {
            SchedulePreview.buildPreviewRequest(
                timezoneRule = "local",
                timezone = resolvedPreviewZone,
                scheduleMode = modeKey.ifEmpty { if (effectiveCron != null) "custom" else "" },
                timeOfDay = SchedulePreview.normalizeTimeOfDay(routine.timeOfDay)
                    ?: SchedulePreview.parseCronFixedTime(effectiveCron),
                daysOfWeek = routine.daysOfWeek,
                dayOfMonth = routine.dayOfMonth ?: SchedulePreview.parseCronFixedDayOfMonth(effectiveCron),
                intervalMinutes = routine.intervalMinutes,
                intervalHours = routine.intervalHours,
                cron = if (modeKey == "custom" || modeKey.isEmpty()) effectiveCron else null,
            )
        }
    }
    LaunchedEffect(previewRequest, isLocalRule, isNonTimed, routine.routineId) {
        if (previewRequest != null) {
            onRequestPreview(previewRequest, false)
        } else {
            onClearPreview()
        }
    }
    val dstNote = remember(isNonTimed, isLocalRule, resolvedPreviewZone, nowMs) {
        if (!isNonTimed && isLocalRule && resolvedPreviewZone != null) {
            SchedulePreview.dstNoteFor(resolvedPreviewZone, java.time.Instant.ofEpochMilli(nowMs))
        } else {
            null
        }
    }
    val timezoneLabel = when {
        explicitTimezone != null -> {
            val label = SchedulePreview.timezoneLabel(explicitTimezone)
            if (label != explicitTimezone) {
                "시간대 · $label (서버 값 $explicitTimezone)"
            } else {
                "시간대 · $explicitTimezone"
            }
        }
        isLocalRule -> "시간대 · 미지정"
        else -> "시간대 · 미지정 (기존 규칙 · 서버 기본)"
    }
    val scheduleText = routine.scheduleSummary?.takeIf { it.isNotBlank() }
        ?: when (modeKey) {
            "off" -> "수동 실행"
            "first_chat" -> "첫 대화 시 실행"
            "interval" -> when {
                routine.intervalHours != null -> "${routine.intervalHours}시간마다"
                routine.intervalMinutes != null -> "${routine.intervalMinutes}분마다"
                else -> "반복 간격"
            }
            else -> effectiveCron?.let { "일정 · $it" } ?: "수동 · 대기"
        }
    val matchesPreview = previewRequest != null && previewState.requestKey == previewRequest.cacheKey()
    val previewRuns = if (matchesPreview && !previewState.isLoading && previewState.errorMessage == null) {
        previewState.nextRunsMs
    } else {
        emptyList()
    }

    AgentFlowModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        sheetGesturesEnabled = false,
        dragHandle = null,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .testTag("routine-detail-sheet")
                .sheetScrollBarrier()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(horizontal = AgentFlowSpacing.s5u, vertical = AgentFlowSpacing.s4u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("일정 상세", style = MaterialTheme.typography.titleLarge, color = tokens.fg)
                TextAction(label = "닫기", onClick = onDismiss)
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                ) {
                    Text(routine.title, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                    if (routine.botName.isNotBlank()) {
                        Text(routine.botName, style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
                    StatusPill(routine.statusLabelKo, routine.statusTone)
                    if (routine.deepDrill) {
                        StatusPill("딥 드릴", StatusTone.RUNNING)
                    }
                }
            }
            DsCard {
                Text("반복 일정", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                Text(scheduleText, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
                if (!isNonTimed) {
                    Text(
                        timezoneLabel,
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            "계산 규칙",
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg3,
                        )
                        StatusPill(
                            text = if (isLocalRule) "지역 시간대" else "기존 규칙",
                            tone = if (isLocalRule) StatusTone.RUNNING else StatusTone.IDLE,
                            modifier = Modifier.testTag("routine-detail-timezone-rule"),
                        )
                    }
                    if (effectiveCron != null && modeKey != "interval") {
                        Text(
                            "Cron: $effectiveCron",
                            style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                            color = tokens.fg3,
                        )
                    }
                    if (onSwitchTimezoneRule != null && canManage) {
                        SecondaryActionButton(
                            label = if (isLocalRule) "기존 규칙으로 되돌리기" else "지역 시간대로 전환",
                            onClick = {
                                val nextRule = if (isLocalRule) "legacy" else "local"
                                if (nextRule == "local" && explicitTimezone == null) {
                                    localSwitchError = "시간대가 지정되지 않아 전환할 수 없습니다. 편집에서 지역을 먼저 선택해 주세요."
                                } else if (nextRule == "local" && !SchedulePreview.isValidIanaTimezone(canonicalTimezone)) {
                                    localSwitchError = "알 수 없는 시간대입니다. 편집에서 지역을 먼저 선택해 주세요."
                                } else {
                                    localSwitchError = null
                                    onSwitchTimezoneRule(nextRule)
                                }
                            },
                            enabled = !isBusy,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("routine-detail-timezone-rule-switch"),
                        )
                    }
                }
            }
            if (dstNote != null) {
                Box(modifier = Modifier.testTag("routine-dst-note")) {
                    NoticeBox(
                        title = "서머타임 전환 예외",
                        body = dstNote,
                        tone = NoticeTone.INFO,
                    )
                }
            }
            if (!isNonTimed) {
                val hasPreviewFailure = matchesPreview && !previewState.isLoading && previewState.errorMessage != null
                Box(modifier = Modifier.testTag("routine-detail-next-runs")) {
                    NoticeBox(
                        title = when {
                            !isLocalRule -> "기존 규칙 · 자동 미리보기 미사용"
                            routine.paused -> "일시정지 상태 · 다음 3회 예정"
                            else -> "다음 3회 예정"
                        },
                        body = when {
                            !isLocalRule -> buildString {
                                append("기존 원문과 실행 이력, 다음 실행 커서를 그대로 유지합니다. 지역 시간대로 전환할 때만 놓친 실행을 다시 돌리지 않고 다음 시각부터 맞춥니다.")
                                routine.nextRunAtEpochMs?.let { nextMs ->
                                    append("\n서버 저장 예정 시각: ")
                                    append(UiFormat.lastSeenLabel(nowMs, nextMs))
                                }
                            }
                            !canPreview -> "보기만 권한에서는 다음 3회 미리보기를 조회할 수 없습니다."
                            explicitTimezone == null ->
                                "시간대가 지정되지 않아 다음 3회 미리보기를 조회할 수 없습니다. 편집에서 시간대를 선택해 주세요."
                            resolvedPreviewZone == null ->
                                "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요. 기존 원문은 유지됩니다."
                            previewRequest == null ->
                                "자동 실행 예정 시각을 계산할 수 없습니다. 편집에서 일정 형식을 확인해 주세요."
                            previewState.isLoading || !matchesPreview ->
                                "다음 3회 시각을 서버에서 계산하는 중입니다…"
                            hasPreviewFailure ->
                                previewState.errorMessage.orEmpty()
                            previewRuns.isEmpty() ->
                                "예정된 다음 실행 시각이 없습니다."
                            else -> {
                                val formatted = SchedulePreview.formatServerNextRuns(
                                    previewRuns,
                                    previewState.timezone ?: resolvedPreviewZone,
                                )
                                if (routine.paused) {
                                    "다시 켜면 실행될 시각:\n$formatted"
                                } else {
                                    formatted
                                }
                            }
                        },
                        tone = if (hasPreviewFailure || routine.paused) NoticeTone.WARN else NoticeTone.INFO,
                    )
                }
                if (
                    hasPreviewFailure &&
                    !previewState.isForbidden &&
                    !previewState.isUnsupported
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.End,
                    ) {
                        TextAction(
                            label = "미리보기 다시 시도",
                            onClick = { onRequestPreview(previewRequest, true) },
                        )
                    }
                }
            } else {
                Box(modifier = Modifier.testTag("routine-detail-next-runs")) {
                    NoticeBox(
                        title = "실행 방식",
                        body = if (modeKey == "off") "수동 실행 전용 일정입니다." else "첫 대화 시 실행되는 일정입니다.",
                        tone = NoticeTone.INFO,
                    )
                }
            }
            if (!routine.promptMd.isNullOrBlank()) {
                DsCard {
                    Text("작업 지침", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                    Text(
                        routine.promptMd.orEmpty(),
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                    )
                }
            }
            if (routine.consecutiveErrors > 0 || !routine.lastTickResult.isNullOrBlank()) {
                NoticeBox(
                    title = if (routine.consecutiveErrors > 0) "최근 실행 오류 (${routine.consecutiveErrors}회)" else "최근 실행 결과",
                    body = routine.lastTickResult.orEmpty().ifBlank { "오류 상세가 없습니다." },
                    tone = if (routine.consecutiveErrors > 0) NoticeTone.WARN else NoticeTone.INFO,
                )
            }
            if (blockedReason != null) {
                NoticeBox(
                    title = "상태 변경 제한",
                    body = blockedReason,
                    tone = NoticeTone.WARN,
                )
            }
            val visibleErrorMessage = errorMessage ?: localSwitchError
            if (visibleErrorMessage != null) {
                NoticeBox(
                    title = "요청을 처리하지 못했습니다",
                    body = visibleErrorMessage,
                    tone = NoticeTone.WARN,
                )
            }
            Text(
                text = "켜기·일시정지·재개는 이 일정에만 적용됩니다. 이미 시작한 실행과 다른 봇·일정의 상태는 바뀌지 않습니다.",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                PrimaryActionButton(
                    label = when {
                        isBusy -> "처리 중…"
                        routine.paused -> "다시 켜기"
                        else -> "일시정지"
                    },
                    onClick = onToggle,
                    enabled = canToggle && !isBusy,
                    modifier = Modifier
                        .weight(1f)
                        .testTag("routine-detail-toggle"),
                )
                SecondaryActionButton(
                    label = "지금 실행",
                    onClick = onRunNow,
                    enabled = canRunNow && !isBusy,
                    modifier = Modifier
                        .weight(1f)
                        .testTag("routine-detail-run-now"),
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                SecondaryActionButton(
                    label = "편집",
                    onClick = onEdit,
                    enabled = canManage && !isBusy,
                    modifier = Modifier
                        .weight(1f)
                        .testTag("routine-detail-edit"),
                )
                SecondaryActionButton(
                    label = "삭제",
                    onClick = onDelete,
                    enabled = canManage && !isBusy,
                    modifier = Modifier
                        .weight(1f)
                        .testTag("routine-detail-delete"),
                )
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(bottom = AgentFlowSpacing.s4u),
                horizontalArrangement = Arrangement.End,
            ) {
                TextAction(label = "담당 봇 열기", onClick = onOpenBot)
            }
        }
    }
}

@Composable
fun RoutinePreRunNoticeDialog(
    routine: BotRoutineSummary,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val scheduleText = routine.scheduleSummary?.takeIf { it.isNotBlank() }
        ?: routine.cron?.takeIf { it.isNotBlank() }?.let { "일정 · $it" }
        ?: "수동 실행"
    val promptPreview = routine.promptMd?.trim()?.takeIf { it.isNotBlank() }?.let { raw ->
        if (raw.length > 140) raw.take(140) + "…" else raw
    }
    NaraAlert(
        onDismissRequest = onDismiss,
        modifier = Modifier.testTag("routine-prerun-notice-dialog"),
        title = {
            Text(
                "예약 스케줄 지금 실행",
                modifier = Modifier.semantics { heading() },
            )
        },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                val targetHeader = if (routine.botName.isNotBlank()) {
                    "${routine.botName} · ${routine.title}"
                } else {
                    routine.title
                }
                Text(
                    text = targetHeader,
                    style = MaterialTheme.typography.titleSmall,
                    color = tokens.fg,
                )
                Text(
                    text = scheduleText,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
                NoticeBox(
                    title = "실행 전 안내",
                    body = buildString {
                        append("데스크톱 호스트에서 즉시 1회 실행되며 기존 정기 예약 일정은 그대로 유지됩니다.")
                        if (routine.deepDrill) {
                            append(" 딥 드릴이 켜져 있어 1단계 전문가 재작성 뒤 2단계 심층 분석을 실행합니다.")
                        }
                        if (routine.paused) {
                            append(" 현재 일시 멈춤 상태지만 1회 즉시 실행은 진행됩니다.")
                        }
                    },
                    tone = if (routine.deepDrill || routine.paused) NoticeTone.WARN else NoticeTone.INFO,
                )
                if (promptPreview != null) {
                    Text(
                        text = promptPreview,
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(
                onClick = onConfirm,
                modifier = Modifier.testTag("routine-prerun-confirm"),
            ) {
                Text("지금 실행", color = tokens.fg)
            }
        },
        dismissButton = {
            TextButton(
                onClick = onDismiss,
                modifier = Modifier.testTag("routine-prerun-cancel"),
            ) {
                Text("취소", color = tokens.fg2)
            }
        },
    )
}

@Composable
fun ScheduleRoutineCard(
    routine: BotRoutineSummary,
    nowMs: Long,
    showControls: Boolean = false,
    canToggle: Boolean = false,
    canManage: Boolean = false,
    canRunNow: Boolean = false,
    isBusy: Boolean = false,
    onOpenBot: (() -> Unit)? = null,
    onToggle: () -> Unit = {},
    onRunNow: () -> Unit = {},
    onEdit: () -> Unit = {},
    onDelete: () -> Unit = {},
) {
    val tokens = AgentFlowTokens.colors
    DsCard(onClick = onOpenBot) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp3),
            ) {
                if (routine.botName.isNotBlank()) {
                    Text(
                        routine.botName,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                    )
                }
                Text(routine.title, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                val scheduleText = routine.scheduleSummary?.takeIf { it.isNotBlank() }
                    ?: routine.nextRunAtEpochMs?.let { nextMs ->
                        val diffMin = ((nextMs - nowMs) / 60_000L).coerceAtLeast(0)
                        "다음 실행 ${UiFormat.clock(nextMs)} (${diffMin}분 뒤)"
                    }
                    ?: routine.cron?.let { "일정 · $it" }
                    ?: "수동 · 대기"
                Text(scheduleText, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                val nextRunMs = routine.nextRunAtEpochMs
                if (nextRunMs != null && !routine.scheduleSummary.isNullOrBlank()) {
                    val diffMin = ((nextRunMs - nowMs) / 60_000L).coerceAtLeast(0)
                    Text(
                        "다음 실행 ${UiFormat.clock(nextRunMs)} (${diffMin}분 뒤)",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
            }
            Column(
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                StatusPill(routine.statusLabelKo, routine.statusTone)
                if (routine.deepDrill) {
                    StatusPill("딥 드릴", StatusTone.RUNNING)
                }
            }
        }
        if (showControls) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                PrimaryActionButton(
                    label = if (isBusy) "처리 중…" else "지금 실행",
                    onClick = onRunNow,
                    enabled = canRunNow && !isBusy,
                    modifier = Modifier.weight(1f),
                )
                SecondaryActionButton(
                    label = if (routine.paused) "다시 켜기" else "일시 멈춤",
                    onClick = onToggle,
                    enabled = canToggle && !isBusy,
                    modifier = Modifier.weight(1f),
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                SecondaryActionButton(
                    label = "편집",
                    onClick = onEdit,
                    enabled = canManage && !isBusy,
                    modifier = Modifier.weight(1f),
                )
                SecondaryActionButton(
                    label = "삭제",
                    onClick = onDelete,
                    enabled = canManage && !isBusy,
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun RoutineEditorSheet(
    titleLabel: String,
    bots: ImmutableList<BotSummary>,
    initialBotId: String,
    lockBot: Boolean,
    initialRoutine: BotRoutineSummary?,
    isSaving: Boolean,
    onDismiss: () -> Unit,
    onSubmit: (String, RoutineWriteSpec) -> Unit,
    defaultTimezone: String = SchedulePreview.deviceDefaultIanaTimezone().orEmpty(),
    nowMs: Long = System.currentTimeMillis(),
    canManage: Boolean = true,
    canPreview: Boolean = canManage,
    previewState: SchedulePreviewState = SchedulePreviewState(),
    onRequestPreview: (SchedulePreviewRequest?, Boolean) -> Unit = { _, _ -> },
    onClearPreview: () -> Unit = {},
    permissionMessage: String? = null,
    errorMessage: String? = null,
    quickInput: String = "",
    isParsingQuickInput: Boolean = false,
    parseErrorMessage: String? = null,
    parsedDraft: ParsedScheduleDraft? = null,
    parsedDraftVersion: Int = 0,
    onQuickInputChange: ((String) -> Unit)? = null,
    onParseQuickInput: (() -> Unit)? = null,
    sessionKey: Any? = initialRoutine?.routineId ?: "new",
) {
    val tokens = AgentFlowTokens.colors
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val initialModeRaw = remember(sessionKey) { initialRoutine?.scheduleMode?.trim().orEmpty() }
    val isUnknownInitialMode = remember(sessionKey) {
        initialRoutine != null &&
            initialModeRaw.isEmpty() &&
            initialRoutine.cron.isNullOrBlank()
    }
    val isIncompleteIntervalInitial = remember(sessionKey) {
        initialRoutine != null &&
            initialModeRaw == "interval" &&
            initialRoutine.intervalMinutes == null &&
            initialRoutine.intervalHours == null
    }
    val isUnsupportedInitialMode = remember(sessionKey) {
        initialRoutine != null &&
            (isUnknownInitialMode || isIncompleteIntervalInitial || (initialModeRaw.isNotEmpty() && supportedModes.none { it.first == initialModeRaw }))
    }
    val isEmptyWeeklyInitial = remember(sessionKey) {
        initialRoutine != null &&
            initialModeRaw == "weekly" &&
            initialRoutine.daysOfWeek.none { it in 0..7 }
    }
    val initialMode = remember(sessionKey) {
        when {
            supportedModes.any { it.first == initialModeRaw } -> initialModeRaw
            isUnsupportedInitialMode -> initialModeRaw
            !initialRoutine?.cron.isNullOrBlank() -> "custom"
            else -> "daily"
        }
    }
    val deviceDefaultTz = remember(sessionKey) {
        SchedulePreview.deviceDefaultIanaTimezone().orEmpty()
    }
    val initialTzRaw = remember(sessionKey) { initialRoutine?.timezone?.trim().orEmpty() }
    val initialTz = remember(sessionKey) {
        when {
            initialRoutine != null && initialTzRaw.isNotEmpty() -> initialTzRaw
            initialRoutine != null && initialTzRaw.isEmpty() -> ""
            else -> SchedulePreview.normalizeTimezone(defaultTimezone)
                .takeIf { it.isNotEmpty() && SchedulePreview.isValidIanaTimezone(it) }
                ?: deviceDefaultTz
        }
    }
    val initialRule = remember(sessionKey) {
        if (initialRoutine == null) "local" else initialRoutine.resolvedTimezoneRule
    }
    val timezoneChoices = remember(sessionKey) {
        SchedulePreview.availableTimezones(initialRoutine?.timezone, defaultTimezone)
    }

    var selectedBotId by remember(sessionKey) { mutableStateOf(initialBotId) }
    var title by remember(sessionKey) { mutableStateOf(initialRoutine?.title.orEmpty()) }
    var scheduleMode by remember(sessionKey) { mutableStateOf(initialMode) }
    var scheduleModified by remember(sessionKey) { mutableStateOf(false) }
    var timeOfDay by remember(sessionKey) {
        mutableStateOf(
            if (initialRoutine != null) {
                SchedulePreview.resolveTimeOfDay(initialRoutine.timeOfDay, initialRoutine.cron)
            } else {
                "09:00"
            },
        )
    }
    var cron by remember(sessionKey) { mutableStateOf(initialRoutine?.cron.orEmpty()) }
    var intervalUnit by remember(sessionKey) {
        mutableStateOf(if (initialRoutine?.intervalHours != null) "hours" else "minutes")
    }
    var intervalValueText by remember(sessionKey) {
        mutableStateOf((initialRoutine?.intervalHours ?: initialRoutine?.intervalMinutes ?: 30).toString())
    }
    var selectedWeekdays by remember(sessionKey) {
        val initial = initialRoutine?.daysOfWeek?.filter { it in 0..7 }?.map { if (it == 7) 0 else it }?.toSet().orEmpty()
        mutableStateOf(initial)
    }
    var dayOfMonthText by remember(sessionKey) {
        mutableStateOf(
            if (initialRoutine != null) {
                SchedulePreview.resolveDayOfMonth(initialRoutine.dayOfMonth, initialRoutine.cron).toString()
            } else {
                "1"
            },
        )
    }
    var timezone by remember(sessionKey) { mutableStateOf(initialTz) }
    var timezoneModified by remember(sessionKey) { mutableStateOf(false) }
    var timezoneRule by remember(sessionKey) { mutableStateOf(initialRule) }
    var timezoneRuleModified by remember(sessionKey) { mutableStateOf(false) }
    var deepDrill by remember(sessionKey) { mutableStateOf(initialRoutine?.deepDrill ?: false) }
    var deepDrillModified by remember(sessionKey) { mutableStateOf(false) }
    var promptMd by remember(sessionKey) { mutableStateOf(initialRoutine?.promptMd.orEmpty()) }
    var lastAppliedDraftVersion by remember(sessionKey) { mutableIntStateOf(parsedDraftVersion) }
    var draftFilledNotice by remember(sessionKey) { mutableStateOf(false) }

    LaunchedEffect(parsedDraftVersion, parsedDraft) {
        if (initialRoutine == null && parsedDraft != null && parsedDraftVersion > lastAppliedDraftVersion) {
            if (parsedDraft.title.isNotBlank()) title = parsedDraft.title
            if (parsedDraft.promptMd.isNotBlank()) promptMd = parsedDraft.promptMd
            val draftMode = parsedDraft.scheduleMode
            scheduleMode = when {
                supportedModes.any { it.first == draftMode } -> draftMode
                !parsedDraft.cron.isNullOrBlank() -> "custom"
                else -> scheduleMode
            }
            parsedDraft.timeOfDay?.takeIf { it.isNotBlank() }?.let {
                timeOfDay = SchedulePreview.normalizeTimeOfDay(it) ?: it
            }
            val draftDays = parsedDraft.daysOfWeek.filter { it in 0..7 }.map { if (it == 7) 0 else it }.toSet()
            if (draftDays.isNotEmpty()) selectedWeekdays = draftDays
            parsedDraft.dayOfMonth?.takeIf { it in 1..31 }?.let { dayOfMonthText = it.toString() }
            if (parsedDraft.intervalHours != null) {
                intervalUnit = "hours"
                intervalValueText = parsedDraft.intervalHours.toString()
            } else if (parsedDraft.intervalMinutes != null) {
                intervalUnit = "minutes"
                intervalValueText = parsedDraft.intervalMinutes.toString()
            }
            parsedDraft.cron?.takeIf { it.isNotBlank() }?.let { cron = it }
            deepDrill = parsedDraft.deepDrill
            deepDrillModified = true
            scheduleModified = true
            lastAppliedDraftVersion = parsedDraftVersion
            draftFilledNotice = true
        }
    }

    val preserveExistingSchedule = (isUnsupportedInitialMode || isEmptyWeeklyInitial) && !scheduleModified
    val isNonTimedMode = scheduleMode == "off" || scheduleMode == "first_chat"
    val isLocalRule = timezoneRule == "local"
    val effectiveDays = when (scheduleMode) {
        "weekly" -> selectedWeekdays.sorted()
        "weekdays" -> listOf(1, 2, 3, 4, 5)
        else -> null
    }
    val parsedDayOfMonth = SchedulePreview.parseDayOfMonth(dayOfMonthText)
    val effectiveDom = if (scheduleMode == "monthly") parsedDayOfMonth else null
    val parsedIntervalValue = intervalValueText.trim().toIntOrNull()
    val effectiveIntervalMinutes = if (scheduleMode == "interval" && intervalUnit == "minutes") {
        parsedIntervalValue?.takeIf { it in 1..1440 }
    } else {
        null
    }
    val effectiveIntervalHours = if (scheduleMode == "interval" && intervalUnit == "hours") {
        parsedIntervalValue?.takeIf { it in 1..24 }
    } else {
        null
    }
    val effectiveCron = if (scheduleMode == "custom") {
        cron.trim().ifBlank { null }
    } else if (scheduleMode == "interval") {
        null
    } else if (preserveExistingSchedule) {
        if (initialModeRaw == "weekly") {
            initialRoutine?.cron?.takeIf { it.isNotBlank() }
        } else {
            null
        }
    } else {
        SchedulePreview.buildCronFromPreset(scheduleMode, timeOfDay, effectiveDays, effectiveDom)
    }
    val canonicalTimezone = SchedulePreview.normalizeTimezone(timezone)
    val previewZone = canonicalTimezone.takeIf {
        it.isNotEmpty() && if (isLocalRule) SchedulePreview.isValidIanaTimezone(it) else SchedulePreview.isValidTimezone(it)
    }
    val scheduleValidationError = when {
        preserveExistingSchedule -> {
            if (isLocalRule && timezoneRuleModified && !isNonTimedMode && previewZone == null) {
                "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요."
            } else {
                null
            }
        }
        isNonTimedMode -> null
        isLocalRule && (initialRoutine == null || timezoneModified || scheduleModified || timezoneRuleModified) && previewZone == null ->
            "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요."
        scheduleModified && canonicalTimezone.isNotEmpty() && previewZone == null ->
            "일정 시간을 변경하려면 서버가 지원하는 시간대를 선택해 주세요."
        timezoneModified && previewZone == null ->
            "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요."
        scheduleMode == "monthly" && parsedDayOfMonth == null ->
            "매월 실행 일자는 1부터 31 사이 숫자로 입력해 주세요."
        scheduleMode == "weekly" && selectedWeekdays.isEmpty() ->
            "실행 요일을 하나 이상 선택해 주세요."
        scheduleMode == "interval" && intervalUnit == "minutes" && effectiveIntervalMinutes == null ->
            "반복 간격(분)은 1부터 1440 사이 숫자로 입력해 주세요."
        scheduleMode == "interval" && intervalUnit == "hours" && effectiveIntervalHours == null ->
            "반복 간격(시간)은 1부터 24 사이 숫자로 입력해 주세요."
        scheduleMode == "custom" && (effectiveCron == null || SchedulePreview.parseCron(effectiveCron) == null) ->
            "표현식을 확인해 주세요"
        scheduleMode != "custom" && scheduleMode != "interval" && !SchedulePreview.isValidTimeOfDay(timeOfDay) ->
            "실행 시각은 HH:MM(00:00~23:59) 형식으로 입력해 주세요."
        else -> null
    }
    val previewRequest = remember(
        preserveExistingSchedule,
        isNonTimedMode,
        isLocalRule,
        scheduleValidationError,
        canPreview,
        previewZone,
        scheduleMode,
        timeOfDay,
        effectiveDays,
        effectiveDom,
        effectiveIntervalMinutes,
        effectiveIntervalHours,
        effectiveCron,
    ) {
        if (
            preserveExistingSchedule ||
            isNonTimedMode ||
            !isLocalRule ||
            scheduleValidationError != null ||
            !canPreview ||
            previewZone == null
        ) {
            null
        } else {
            SchedulePreview.buildPreviewRequest(
                timezoneRule = "local",
                timezone = previewZone,
                scheduleMode = scheduleMode,
                timeOfDay = timeOfDay,
                daysOfWeek = effectiveDays,
                dayOfMonth = effectiveDom,
                intervalMinutes = effectiveIntervalMinutes,
                intervalHours = effectiveIntervalHours,
                cron = effectiveCron,
            )
        }
    }
    LaunchedEffect(previewRequest, sessionKey) {
        if (previewRequest != null) {
            onRequestPreview(previewRequest, false)
        } else {
            onClearPreview()
        }
    }
    val matchesPreview = previewRequest != null && previewState.requestKey == previewRequest.cacheKey()
    val previewOccurrences = if (matchesPreview && !previewState.isLoading && previewState.errorMessage == null) {
        previewState.nextRunsMs
    } else {
        emptyList()
    }
    val dstNote = remember(preserveExistingSchedule, isNonTimedMode, isLocalRule, previewZone, nowMs) {
        if (!preserveExistingSchedule && !isNonTimedMode && isLocalRule && previewZone != null) {
            SchedulePreview.dstNoteFor(previewZone, java.time.Instant.ofEpochMilli(nowMs))
        } else {
            null
        }
    }
    val allTimezones = remember(timezoneChoices, canonicalTimezone) {
        if (canonicalTimezone in timezoneChoices || !SchedulePreview.isValidIanaTimezone(canonicalTimezone)) {
            timezoneChoices
        } else {
            listOf(canonicalTimezone) + timezoneChoices
        }
    }

    AgentFlowModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        sheetGesturesEnabled = false,
        dragHandle = null,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .testTag("routine-editor-sheet")
                .sheetScrollBarrier()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .imePadding()
                .padding(horizontal = AgentFlowSpacing.s5u, vertical = AgentFlowSpacing.s4u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(titleLabel, style = MaterialTheme.typography.titleLarge, color = tokens.fg)
                TextAction(label = "닫기", onClick = onDismiss)
            }
            NoticeBox(
                title = if (initialRoutine == null) "기본 일시정지 상태로 등록됩니다" else "현재 상태가 유지됩니다",
                body = if (initialRoutine == null) {
                    "저장해도 바로 실행되지 않습니다. 일정 상세에서 직접 켜 주세요."
                } else {
                    "현재 상태(${if (initialRoutine.paused) "일시정지" else "켜짐"})는 바뀌지 않습니다. 켜기·일시정지·재개는 일정 상세에서만 바꿀 수 있습니다."
                },
                tone = NoticeTone.INFO,
            )
            if (!canManage && !permissionMessage.isNullOrBlank()) {
                NoticeBox(
                    title = "저장 제한",
                    body = permissionMessage,
                    tone = NoticeTone.WARN,
                )
            }
            if (errorMessage != null) {
                NoticeBox(
                    title = "저장하지 못했습니다",
                    body = errorMessage,
                    tone = NoticeTone.WARN,
                )
            }
            if (initialRoutine == null && onQuickInputChange != null && onParseQuickInput != null) {
                DsCard {
                    Text(
                        "말로 초안 채우기",
                        style = MaterialTheme.typography.titleSmall,
                        color = tokens.fg,
                    )
                    Text(
                        "아래 입력 칸만 채우며 자동으로 등록되지 않습니다.",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                    OutlinedTextField(
                        value = quickInput,
                        onValueChange = {
                            draftFilledNotice = false
                            onQuickInputChange(it)
                        },
                        placeholder = {
                            Text(
                                "예: 매일 오전 9시 지난밤 변경 사항 요약",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg3,
                            )
                        },
                        singleLine = false,
                        minLines = 2,
                        maxLines = 4,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("routine-say-input"),
                        colors = OutlinedTextFieldDefaults.colors(
                            focusedTextColor = tokens.fg,
                            unfocusedTextColor = tokens.fg,
                            focusedBorderColor = tokens.fg2,
                            unfocusedBorderColor = tokens.line,
                        ),
                    )
                    if (parseErrorMessage != null) {
                        NoticeBox(
                            title = "초안을 채우지 못했습니다",
                            body = parseErrorMessage,
                            tone = NoticeTone.WARN,
                        )
                    } else if (draftFilledNotice) {
                        Box(modifier = Modifier.testTag("routine-say-filled-notice")) {
                            NoticeBox(
                                title = "초안을 채웠습니다",
                                body = "아래 칸을 확인한 뒤 저장하세요. 아직 등록되지 않았습니다.",
                                tone = NoticeTone.INFO,
                            )
                        }
                    }
                    SecondaryActionButton(
                        label = if (isParsingQuickInput) "해석 중…" else "초안 채우기",
                        onClick = onParseQuickInput,
                        enabled = canManage && quickInput.isNotBlank() && !isParsingQuickInput,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("routine-say-fill"),
                    )
                }
            }
            if (!lockBot && bots.isNotEmpty()) {
                Text("담당 봇", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    bots.forEach { bot ->
                        ScheduleChoiceChip(
                            label = bot.displayName,
                            selected = bot.botId == selectedBotId,
                            onClick = { selectedBotId = bot.botId },
                        )
                    }
                }
            }
            OutlinedTextField(
                value = title,
                onValueChange = { title = it },
                label = { Text("일정 제목") },
                singleLine = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("routine-title-input"),
            )
            Text("반복 주기", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
            if (preserveExistingSchedule) {
                NoticeBox(
                    title = if (isEmptyWeeklyInitial) "기존 요일 설정을 유지합니다" else "기존 반복 방식을 유지합니다",
                    body = if (isEmptyWeeklyInitial) {
                        "요일이 비어 있는 매주 일정입니다. 아래 주기를 직접 바꾸지 않으면 기존 설정을 덮어쓰지 않습니다."
                    } else if (initialModeRaw.isEmpty()) {
                        "현재 반복 방식을 확인할 수 없어 기존 주기를 그대로 유지합니다. 아래 주기를 직접 선택하면 변경됩니다."
                    } else {
                        "현재 반복 방식($initialModeRaw)은 이 화면에서 직접 편집할 수 없어 기존 주기를 그대로 유지합니다."
                    },
                    tone = NoticeTone.INFO,
                    modifier = Modifier.testTag("routine-preserve-schedule-notice"),
                )
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                supportedModes.forEach { (modeKey, modeLabel) ->
                    ScheduleChoiceChip(
                        label = modeLabel,
                        selected = scheduleMode == modeKey,
                        onClick = {
                            scheduleMode = modeKey
                            scheduleModified = true
                        },
                        modifier = Modifier.testTag("routine-mode-$modeKey"),
                    )
                }
            }
            if (!preserveExistingSchedule && scheduleMode == "weekly") {
                Text("실행 요일", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    weekdayChoices.forEach { (dayNum, dayLabel) ->
                        val active = dayNum in selectedWeekdays
                        ScheduleChoiceChip(
                            label = dayLabel,
                            selected = active,
                            onClick = {
                                scheduleModified = true
                                selectedWeekdays = if (active) {
                                    if (selectedWeekdays.size > 1) selectedWeekdays - dayNum else selectedWeekdays
                                } else {
                                    selectedWeekdays + dayNum
                                }
                            },
                        )
                    }
                }
            }
            if (!preserveExistingSchedule && scheduleMode == "monthly") {
                OutlinedTextField(
                    value = dayOfMonthText,
                    onValueChange = {
                        scheduleModified = true
                        dayOfMonthText = it.filter(Char::isDigit).take(2)
                    },
                    label = { Text("매월 실행 일자 (1~31)") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("routine-day-of-month-input"),
                )
            }
            if (!preserveExistingSchedule && scheduleMode == "interval") {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    OutlinedTextField(
                        value = intervalValueText,
                        onValueChange = { raw ->
                            scheduleModified = true
                            intervalValueText = raw.filter(Char::isDigit).take(4)
                        },
                        label = { Text(if (intervalUnit == "hours") "간격 (1~24시간)" else "간격 (1~1440분)") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier
                            .weight(1f)
                            .testTag("routine-interval-value"),
                    )
                    ScheduleChoiceChip(
                        label = "분",
                        selected = intervalUnit == "minutes",
                        onClick = {
                            scheduleModified = true
                            intervalUnit = "minutes"
                        },
                        modifier = Modifier.testTag("routine-interval-unit-minutes"),
                    )
                    ScheduleChoiceChip(
                        label = "시간",
                        selected = intervalUnit == "hours",
                        onClick = {
                            scheduleModified = true
                            intervalUnit = "hours"
                        },
                        modifier = Modifier.testTag("routine-interval-unit-hours"),
                    )
                }
            } else if (!preserveExistingSchedule && scheduleMode == "custom") {
                OutlinedTextField(
                    value = cron,
                    onValueChange = {
                        scheduleModified = true
                        cron = it
                    },
                    label = { Text("Cron 식 (예: 0 9 * * *)") },
                    singleLine = true,
                    textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("routine-cron-input"),
                )
            } else if (!preserveExistingSchedule && !isNonTimedMode) {
                OutlinedTextField(
                    value = timeOfDay,
                    onValueChange = {
                        scheduleModified = true
                        timeOfDay = it
                    },
                    label = { Text("실행 시각 (HH:MM, 24시간)") },
                    singleLine = true,
                    textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("routine-time-input"),
                )
            }
            if (!isNonTimedMode) {
                Text("시간대", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    allTimezones.forEach { tz ->
                        ScheduleChoiceChip(
                            label = SchedulePreview.timezoneLabel(tz),
                            selected = canonicalTimezone == tz,
                            onClick = {
                                timezone = tz
                                timezoneModified = true
                            },
                            modifier = Modifier.testTag("routine-tz-$tz"),
                        )
                    }
                }
                if (previewZone != null) {
                    val isDeviceDefault = initialRoutine == null && !timezoneModified && previewZone == deviceDefaultTz
                    Text(
                        text = buildString {
                            append(if (isDeviceDefault) "기기 기본 제안: " else "선택한 시간대: ")
                            append("${SchedulePreview.timezoneLabel(previewZone)} (서버 값 $previewZone)")
                            if (initialRoutine == null && previewZone != "Asia/Seoul") {
                                append("\n한국 시간(서울)을 쓰려면 맨 위 '한국 시간(서울)'을 선택하세요.")
                            }
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
                if (initialRoutine != null && !timezoneModified && timezone.isEmpty()) {
                    Text(
                        text = "시간대 미지정 — 직접 선택하지 않으면 서버 기본 시간대를 유지합니다.",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                } else if (initialRoutine != null && !timezoneModified && !SchedulePreview.isValidIanaTimezone(timezone)) {
                    Text(
                        text = if (SchedulePreview.isValidTimezone(timezone)) {
                            "기존 시간대($timezone)는 고정 시차·구형 형식입니다. 직접 선택하지 않으면 원문을 유지합니다."
                        } else {
                            "기존 시간대($timezone)는 서버 지원 목록 밖입니다. 직접 선택하지 않으면 원문을 유지합니다."
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
                if (initialRoutine != null) {
                    Text("계산 규칙", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        ScheduleChoiceChip(
                            label = "기존 규칙",
                            selected = !isLocalRule,
                            onClick = {
                                timezoneRule = "legacy"
                                timezoneRuleModified = true
                            },
                            modifier = Modifier.testTag("routine-timezone-rule-legacy"),
                        )
                        ScheduleChoiceChip(
                            label = "지역 시간대",
                            selected = isLocalRule,
                            onClick = {
                                timezoneRule = "local"
                                timezoneRuleModified = true
                            },
                            modifier = Modifier.testTag("routine-timezone-rule-local"),
                        )
                    }
                    if (!isLocalRule) {
                        Text(
                            text = "기존 원문과 실행 이력, 다음 실행 커서를 유지합니다. 지역 시간대로 바꿀 때만 놓친 실행을 다시 돌리지 않고 다음 시각부터 맞춥니다.",
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg3,
                        )
                    }
                }
                if (dstNote != null) {
                    Box(modifier = Modifier.testTag("routine-dst-note")) {
                        NoticeBox(
                            title = "서머타임 전환 예외",
                            body = dstNote,
                            tone = NoticeTone.INFO,
                        )
                    }
                }
            }
            if (!isNonTimedMode) {
                val hasPreviewFailure = matchesPreview && !previewState.isLoading && previewState.errorMessage != null
                Box(modifier = Modifier.testTag("routine-next-runs-preview")) {
                    NoticeBox(
                        title = if (effectiveCron != null && scheduleMode != "interval") "다음 3회 미리보기 · $effectiveCron" else "다음 3회 미리보기",
                        body = when {
                            preserveExistingSchedule ->
                                "기존 반복 설정을 유지합니다. 저장 후 일정 상세에서 확인할 수 있습니다."
                            !isLocalRule ->
                                "기존 규칙(legacy)을 유지합니다. 지역 시간대로 전환할 때만 다음 3회 미리보기를 서버에서 계산합니다."
                            scheduleValidationError != null -> scheduleValidationError
                            !canPreview -> "보기만 권한에서는 다음 3회 미리보기를 조회할 수 없습니다."
                            previewRequest == null -> "예정 시각을 계산할 수 없습니다. 일정 표현식을 확인해 주세요."
                            previewState.isLoading || !matchesPreview -> "다음 3회 시각을 서버에서 계산하는 중입니다…"
                            hasPreviewFailure -> previewState.errorMessage.orEmpty()
                            previewOccurrences.isEmpty() -> "예정된 다음 실행 시각이 없습니다."
                            else -> {
                                val resolvedZone = previewState.timezone ?: previewZone.orEmpty()
                                "${SchedulePreview.formatServerNextRuns(previewOccurrences, resolvedZone)}\n($resolvedZone)"
                            }
                        },
                        tone = when {
                            scheduleValidationError != null || hasPreviewFailure -> NoticeTone.WARN
                            else -> NoticeTone.INFO
                        },
                    )
                }
                if (
                    hasPreviewFailure &&
                    !previewState.isForbidden &&
                    !previewState.isUnsupported
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.End,
                    ) {
                        TextAction(
                            label = "미리보기 다시 시도",
                            onClick = { onRequestPreview(previewRequest, true) },
                        )
                    }
                }
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("딥 드릴 (2단계 심화 분석)", style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
                    Text(
                        "단순 요약 대신 1단계 프롬프트 심화 후 2단계 비교·제안 생성",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
                DsSwitch(
                    checked = deepDrill,
                    onCheckedChange = {
                        deepDrill = it
                        deepDrillModified = true
                    },
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("작업 지침", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                TextAction(
                    label = "기능 비교 딥드릴 프리셋",
                    onClick = {
                        promptMd = FEATURE_COMPARE_DEEP_DRILL_PROMPT
                        deepDrill = true
                        deepDrillModified = true
                        if (title.isBlank()) {
                            title = "기능 추가 비교 · 반영 제안"
                        }
                    },
                )
            }
            OutlinedTextField(
                value = promptMd,
                onValueChange = { promptMd = it },
                placeholder = { Text("예약 시각에 봇에게 보낼 지시 내용을 입력하세요") },
                minLines = 4,
                maxLines = 8,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("routine-prompt-input"),
            )
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(bottom = AgentFlowSpacing.s4u),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                SecondaryActionButton(
                    label = "취소",
                    onClick = onDismiss,
                    modifier = Modifier.weight(1f),
                )
                PrimaryActionButton(
                    label = if (isSaving) "저장 중…" else "저장",
                    onClick = {
                        val isCreate = initialRoutine == null
                        val includeSchedule = isCreate || scheduleModified
                        val switchingToLocal = !isCreate && timezoneRuleModified && isLocalRule
                        val includeTimezone = isCreate || timezoneModified || (switchingToLocal && !isNonTimedMode && previewZone != null)
                        val includeTimezoneRule = isCreate || timezoneRuleModified
                        val includeDeepDrill = isCreate || deepDrillModified
                        val savedTimezone = if (includeTimezone) canonicalTimezone else initialTzRaw
                        onSubmit(
                            selectedBotId,
                            RoutineWriteSpec(
                                title = title.trim().ifBlank { promptMd.trim().take(48).ifBlank { "예약 스케줄" } },
                                promptMd = promptMd.trim().ifBlank { title.trim() },
                                scheduleMode = if (includeSchedule) scheduleMode else initialModeRaw,
                                timeOfDay = if (includeSchedule && scheduleMode != "custom" && scheduleMode != "interval" && !isNonTimedMode) {
                                    SchedulePreview.normalizeTimeOfDay(timeOfDay) ?: timeOfDay.trim()
                                } else {
                                    null
                                },
                                daysOfWeek = if (includeSchedule) effectiveDays else null,
                                dayOfMonth = if (includeSchedule) effectiveDom else null,
                                intervalMinutes = if (includeSchedule) effectiveIntervalMinutes else null,
                                intervalHours = if (includeSchedule) effectiveIntervalHours else null,
                                cron = if (includeSchedule) effectiveCron else initialRoutine?.cron,
                                timezone = savedTimezone,
                                timezoneRule = if (isCreate) "local" else if (includeTimezoneRule) timezoneRule else initialRoutine.timezoneRule,
                                deepDrill = if (includeDeepDrill) deepDrill else initialRoutine.deepDrill,
                                paused = if (isCreate) true else initialRoutine.paused,
                                includePaused = isCreate,
                                includeSchedule = includeSchedule,
                                includeTimezone = includeTimezone,
                                includeTimezoneRule = includeTimezoneRule,
                                includeDeepDrill = includeDeepDrill,
                            ),
                        )
                    },
                    enabled = canManage &&
                        !isSaving &&
                        selectedBotId.isNotBlank() &&
                        (title.isNotBlank() || promptMd.isNotBlank()) &&
                        scheduleValidationError == null,
                    modifier = Modifier
                        .weight(1f)
                        .testTag("routine-editor-save"),
                )
            }
        }
    }
}

@Composable
private fun ScheduleChoiceChip(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    Box(
        modifier = modifier
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .clip(shape)
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .heightIn(min = AgentFlowComponentSize.pillSm)
                .clip(shape)
                .background(if (selected) tokens.fg else tokens.s2, shape)
                .border(AgentFlowBorder.hairline, if (selected) tokens.fg else tokens.line, shape)
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = label,
                style = MaterialTheme.typography.labelMedium,
                color = if (selected) tokens.bg else tokens.fg2,
            )
        }
    }
}
