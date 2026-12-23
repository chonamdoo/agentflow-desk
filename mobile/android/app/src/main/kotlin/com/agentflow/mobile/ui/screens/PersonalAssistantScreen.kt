package com.agentflow.mobile.ui.screens

import android.Manifest
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.DsCheckbox
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.model.ConnectionExpiredNotice
import com.agentflow.mobile.ui.components.ConnectionExpiredButton
import com.agentflow.mobile.ui.components.ConnectionExpiredLine
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.DevicePermissionStatus
import com.agentflow.mobile.core.model.PendingDeviceQueryRequest
import com.agentflow.mobile.core.model.PersonalActionState
import com.agentflow.mobile.core.model.PersonalActionSummaryModel
import com.agentflow.mobile.core.model.PersonalDeviceScope
import com.agentflow.mobile.core.model.PersonalQueryKind
import com.agentflow.mobile.core.model.PersonalWebHandoffState
import com.agentflow.mobile.core.model.PrimaryUiLabels
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.DeviceConsentPreview
import com.agentflow.mobile.viewmodel.PersonalActionFeedback
import com.agentflow.mobile.viewmodel.PersonalAssistantUiState

@Composable
fun PersonalAssistantScreen(
    state: PersonalAssistantUiState,
    onRefresh: () -> Unit,
    onCalendarPermissionResult: (Boolean) -> Unit,
    onToggleCalendar: (Long) -> Unit,
    onPrepareCalendarPreview: (PendingDeviceQueryRequest) -> Unit,
    onPrepareContactPreview: (PendingDeviceQueryRequest, Uri?) -> Unit,
    onConfirmShareConsent: () -> Unit,
    onCancelConsentPreview: () -> Unit,
    onDenyDeviceQuery: (PendingDeviceQueryRequest) -> Unit,
    onRequestBiometricForAction: (PersonalActionSummaryModel) -> Unit,
    onRejectAction: (PersonalActionSummaryModel) -> Unit,
    onExecuteAction: (PersonalActionSummaryModel) -> Unit,
    onReconcileAction: (PersonalActionSummaryModel) -> Unit,
    onWebHandoffSessionInputChange: (String) -> Unit,
    onRefreshWebHandoffStatus: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    botNames: Map<String, String> = emptyMap(),
    onReconnectExpired: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    fun botName(botId: String) = botNames[botId]?.takeIf { it.isNotBlank() } ?: "이름을 확인하지 못한 봇"
    var pendingContactRequest by remember { mutableStateOf<PendingDeviceQueryRequest?>(null) }

    val calendarPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        onCalendarPermissionResult(granted)
    }

    val contactPickerLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.PickContact(),
    ) { uri ->
        val req = pendingContactRequest
        pendingContactRequest = null
        if (req != null) {
            onPrepareContactPreview(req, uri)
        }
    }

    ScreenList(modifier = modifier.testTag("personal_assistant_screen")) {
        item {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                BackHeader(
                    onBack = onBack,
                    trailing = if (onReconnectExpired != null) {
                        { ConnectionExpiredButton(onReconnectExpired) }
                    } else {
                        null
                    },
                )
                if (onReconnectExpired != null) ConnectionExpiredLine(onReconnectExpired)
            }
        }

        item { ScreenTitle("기기 조회 · 외부 작업 확인") }

        item {
            SecondaryActionButton(
                label = if (state.loading) "상태 확인 중..." else "최신 상태 새로 고침",
                onClick = onRefresh,
                enabled = !state.loading,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("personal_refresh_button"),
                icon = DsIcons.Retry,
            )
        }

        state.scopeBlockReason?.let { reason ->
            item {
                NoticeBox(
                    title = "조작 차단됨",
                    body = reason,
                    icon = DsIcons.Lock,
                    tone = NoticeTone.DANGER,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("personal_scope_lock_notice"),
                )
            }
        }

        state.notice?.let { notice ->
            item {
                NoticeBox(
                    title = "처리 안내",
                    body = notice,
                    icon = DsIcons.Info,
                    tone = NoticeTone.INFO,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("personal_notice_box"),
                )
            }
        }

        state.error?.takeUnless {
            onReconnectExpired != null && it == ConnectionExpiredNotice.MESSAGE_KO
        }?.let { err ->
            item {
                NoticeBox(
                    title = "확인 필요",
                    body = err,
                    icon = DsIcons.Warning,
                    tone = NoticeTone.WARN,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("personal_error_box"),
                )
            }
        }

        item {
            SectionLabel("연결별 읽기 · 승인 상태")
        }

        item {
            DsCard(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("personal_connections_card"),
                contentPadding = 16,
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    KeyValueRow("기기 권한", PrimaryUiLabels.mobileScopeLabelKo(state.activeScope))
                    KeyValueRow(
                        "기기 조회 표지",
                        if (state.capabilities.verified && state.capabilities.deviceQuery) "사용 가능" else "닫힘",
                    )
                    KeyValueRow(
                        "외부 작업 승인 표지",
                        if (state.capabilities.verified && state.capabilities.action) "사용 가능" else "닫힘",
                    )
                    if (state.connections.isEmpty()) {
                        Text(
                            text = "표시할 외부 계정 연결이 없습니다.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                        )
                    } else {
                        state.connections.forEach { conn ->
                            HorizontalDivider(color = tokens.line)
                            Column(
                                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                                modifier = Modifier.semantics(mergeDescendants = true) {
                                    contentDescription = "${conn.label} 읽기 ${if (conn.canRead) "허용" else "차단"} 승인 ${if (conn.canApprove) "허용" else "차단"}"
                                },
                            ) {
                                Text(
                                    text = "${conn.label} (${conn.kind})",
                                    style = MaterialTheme.typography.titleSmall,
                                    color = tokens.fg,
                                )
                                Row(
                                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    StatusPill(
                                        text = if (conn.canRead) "읽기 가능" else "읽기 차단",
                                        tone = if (conn.canRead) StatusTone.DONE else StatusTone.NEEDS,
                                    )
                                    StatusPill(
                                        text = if (conn.canApprove) "승인 가능" else "승인 차단",
                                        tone = if (conn.canApprove) StatusTone.DONE else StatusTone.FAILED,
                                    )
                                }
                                conn.blockReason?.let { block ->
                                    Text(
                                        text = block,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = tokens.fg3,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }

        state.consentPreview?.let { preview ->
            item {
                SectionLabel("공유 전 최종 확인")
            }
            item {
                ConsentPreviewCard(
                    preview = preview,
                    botName = botName(preview.request.botId),
                    canShare = onReconnectExpired == null && state.canShareDeviceData,
                    busy = preview.request.requestId in state.busyQueryRequestIds,
                    onConfirm = onConfirmShareConsent,
                    onCancel = onCancelConsentPreview,
                )
            }
        }

        item {
            SectionLabel("기기 일정 · 선택 연락처 조회 요청")
        }

        item {
            DsCard(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("personal_permissions_card"),
                contentPadding = 16,
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "일정 권한 상태",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg2,
                        )
                        StatusPill(
                            text = permissionLabel(state.calendarPermissionStatus, state.loading),
                            tone = permissionTone(state.calendarPermissionStatus, state.loading),
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "연락처 선택 상태",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg2,
                        )
                        StatusPill(
                            text = permissionLabel(state.contactPermissionStatus, state.loading),
                            tone = permissionTone(state.contactPermissionStatus, state.loading),
                        )
                    }
                    Text(
                        text = "일정은 제목 없이 바쁨 시간 구간만 읽으며, 연락처는 전체 열람 권한 없이 시스템 선택기로 고른 한 명의 허용 항목만 공유합니다.",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                    if (state.calendarPermissionStatus != DevicePermissionStatus.GRANTED &&
                        state.calendarPermissionStatus != DevicePermissionStatus.OFFLINE
                    ) {
                        SecondaryActionButton(
                            label = "일정 읽기 권한 요청",
                            onClick = {
                                calendarPermissionLauncher.launch(Manifest.permission.READ_CALENDAR)
                            },
                            enabled = state.canShareDeviceData,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("personal_request_calendar_permission"),
                            icon = DsIcons.Schedule,
                        )
                    }
                    if (state.availableCalendars.isNotEmpty()) {
                        HorizontalDivider(color = tokens.line)
                        Text(
                            text = "조회할 캘린더 선택",
                            style = MaterialTheme.typography.labelLarge,
                            color = tokens.fg,
                        )
                        state.availableCalendars.forEach { cal ->
                            val chosen = cal.calendarId in state.selectedCalendarIds
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .toggleable(chosen, enabled = state.canShareDeviceData, role = Role.Checkbox) {
                                        onToggleCalendar(cal.calendarId)
                                    }
                                    .heightIn(min = 48.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            ) {
                                DsCheckbox(checked = chosen, enabled = state.canShareDeviceData)
                                Column {
                                    Text(
                                        text = cal.displayName,
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = tokens.fg,
                                    )
                                    if (cal.accountName.isNotBlank()) {
                                        Text(
                                            text = cal.accountName,
                                            style = MaterialTheme.typography.bodySmall,
                                            color = tokens.fg3,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if (state.pendingDeviceQueries.isEmpty()) {
            item {
                EmptyStateCard(
                    title = "대기 중인 기기 조회 요청 없음",
                    body = "봇이 일정 바쁨 구간이나 선택한 연락처 공유를 요청하면 여기에서 범위 확인 후 승인할 수 있습니다.",
                )
            }
        } else {
            items(
                count = state.pendingDeviceQueries.size,
                key = { idx -> state.pendingDeviceQueries[idx].requestId },
            ) { idx ->
                val req = state.pendingDeviceQueries[idx]
                PendingDeviceQueryCard(
                    request = req,
                    botName = botName(req.botId),
                    canShare = onReconnectExpired == null && state.canShareDeviceData,
                    hasSelectedCalendar = state.selectedCalendarIds.isNotEmpty(),
                    busy = req.requestId in state.busyQueryRequestIds,
                    onPrepareCalendar = { onPrepareCalendarPreview(req) },
                    onPickContact = {
                        pendingContactRequest = req
                        contactPickerLauncher.launch(null)
                    },
                    onDeny = { onDenyDeviceQuery(req) },
                )
            }
        }

        item {
            SectionLabel("외부 작업 승인")
        }

        if (state.actions.isEmpty()) {
            item {
                EmptyStateCard(
                    title = "표시할 외부 작업 없음",
                    body = "메일 발송·메시지 발송·일정 등록 승인이 생성되면 이 화면에서 생체 확인 후 처리합니다.",
                )
            }
        } else {
            items(
                count = state.actions.size,
                key = { idx -> state.actions[idx].actionId },
            ) { idx ->
                val action = state.actions[idx]
                PersonalActionCard(
                    action = action,
                    botName = botName(action.botId),
                    accountLabel = action.accountId.ifBlank {
                        state.connections.firstOrNull { it.connectionId == action.connectionId }?.label ?: "계정 이름 없음"
                    },
                    feedback = state.actionFeedback[action.actionId],
                    blockReason = state.scopeBlockReason,
                    canDecide = onReconnectExpired == null && state.canDecideAction(action),
                    busy = action.actionId in state.busyActionIds,
                    onApprove = { onRequestBiometricForAction(action) },
                    onReject = { onRejectAction(action) },
                    canExecute = onReconnectExpired == null && state.canExecuteAction(action),
                    canReconcile = state.canReconcileAction(action),
                    onExecute = { onExecuteAction(action) },
                    onReconcile = { onReconcileAction(action) },
                )
            }
        }

        item {
            SectionLabel("웹 로그인 인계 상태")
        }

        item {
            WebHandoffStatusCard(
                state = state,
                onSessionInputChange = onWebHandoffSessionInputChange,
                onCheckStatus = onRefreshWebHandoffStatus,
            )
        }
    }
}

@Composable
private fun ConsentPreviewCard(
    preview: DeviceConsentPreview,
    botName: String,
    canShare: Boolean,
    busy: Boolean,
    onConfirm: () -> Unit,
    onCancel: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("personal_consent_preview_card"),
        contentPadding = 16,
        borderColorOverride = tokens.needs.copy(alpha = 0.5f),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            Text(
                text = "전송 전 동의 확인",
                style = MaterialTheme.typography.titleMedium,
                color = tokens.fg,
            )
            KeyValueRow("대상 봇", botName)
            KeyValueRow("요청 종류", preview.request.queryKind.labelKo)
            when (preview) {
                is DeviceConsentPreview.CalendarBusy -> {
                    val scope = preview.request.scope as PersonalDeviceScope.CalendarBusy
                    KeyValueRow("조회 구간", "${scope.startIso} ~ ${scope.endIso}")
                    KeyValueRow("시간대", scope.timeZone)
                    KeyValueRow("전달 항목", "바쁨 시간 구간 ${preview.intervals.size}건 (일정 제목·메모 미전송)")
                    if (preview.selectedCalendars.isNotEmpty()) {
                        KeyValueRow(
                            "선택 캘린더",
                            preview.selectedCalendars.joinToString(", ") { it.displayName },
                        )
                    }
                }
                is DeviceConsentPreview.ContactSelected -> {
                    KeyValueRow(
                        "전달 필드",
                        preview.selectedContact.fields.keys.joinToString(", ") { it.labelKo },
                    )
                    preview.selectedContact.fields.forEach { (field, value) ->
                        KeyValueRow(field.labelKo, value)
                    }
                }
            }
            PrimaryActionButton(
                label = if (busy) "공유 전송 중..." else "위 범위만 공유 승인",
                onClick = onConfirm,
                enabled = canShare && !busy,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("personal_confirm_share_button"),
                icon = DsIcons.Check,
            )
            SecondaryActionButton(
                label = "공유 취소",
                onClick = onCancel,
                enabled = !busy,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("personal_cancel_share_button"),
                icon = DsIcons.Close,
            )
        }
    }
}

@Composable
private fun PendingDeviceQueryCard(
    request: PendingDeviceQueryRequest,
    botName: String,
    canShare: Boolean,
    hasSelectedCalendar: Boolean,
    busy: Boolean,
    onPrepareCalendar: () -> Unit,
    onPickContact: () -> Unit,
    onDeny: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("personal_query_card_${request.requestId}"),
        contentPadding = 16,
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = request.queryKind.labelKo,
                    style = MaterialTheme.typography.titleSmall,
                    color = tokens.fg,
                )
                StatusPill(text = "동의 대기", tone = StatusTone.NEEDS)
            }
            KeyValueRow("요청 봇", botName)
            when (val scope = request.scope) {
                is PersonalDeviceScope.CalendarBusy -> {
                    KeyValueRow("기간", "${scope.startIso} ~ ${scope.endIso}")
                    KeyValueRow("시간대", scope.timeZone)
                }
                is PersonalDeviceScope.ContactSelected -> {
                    KeyValueRow(
                        "요청 필드",
                        scope.allowedFields.joinToString(", ") { it.labelKo },
                    )
                }
            }
            KeyValueRow("만료 시각", request.expiresAtIso)
            if (request.queryKind == PersonalQueryKind.CALENDAR_BUSY) {
                PrimaryActionButton(
                    label = "일정 바쁨 구간 미리보기",
                    onClick = onPrepareCalendar,
                    enabled = canShare && hasSelectedCalendar && !busy,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("personal_preview_calendar_${request.requestId}"),
                    icon = DsIcons.Schedule,
                )
            } else {
                PrimaryActionButton(
                    label = "시스템 선택기로 연락처 1명 고르기",
                    onClick = onPickContact,
                    enabled = canShare && !busy,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("personal_pick_contact_${request.requestId}"),
                    icon = DsIcons.Person,
                )
            }
            DangerActionButton(
                label = "조회 거절",
                onClick = onDeny,
                enabled = canShare && !busy,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("personal_deny_query_${request.requestId}"),
                icon = DsIcons.Close,
            )
        }
    }
}

@Composable
private fun PersonalActionCard(
    action: PersonalActionSummaryModel,
    botName: String,
    accountLabel: String,
    feedback: PersonalActionFeedback?,
    blockReason: String?,
    canDecide: Boolean,
    busy: Boolean,
    onApprove: () -> Unit,
    onReject: () -> Unit,
    canExecute: Boolean,
    canReconcile: Boolean,
    onExecute: () -> Unit,
    onReconcile: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("personal_action_card_${action.actionId}"),
        contentPadding = 16,
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = action.actionKind.labelKo,
                    style = MaterialTheme.typography.titleSmall,
                    color = tokens.fg,
                )
                StatusPill(
                    text = action.effectiveState.labelKo,
                    tone = actionTone(action.effectiveState),
                )
            }
            KeyValueRow("대상 봇", botName)
            KeyValueRow("계정", accountLabel)
            KeyValueRow("대상", action.previewSummary)
            if (action.isResolved) {
                val (resolvedTitle, resolvedTone, resolvedIcon) = resolvedNotice(action.effectiveState)
                NoticeBox(
                    title = resolvedTitle,
                    body = listOfNotNull(
                        "처리 상태: ${action.effectiveState.labelKo}",
                        action.approvedDeviceKo?.let { "승인한 기기: $it" },
                        action.outcomeReasonKo?.let { "이유: $it" },
                    ).joinToString("\n"),
                    icon = resolvedIcon,
                    tone = resolvedTone,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("personal_action_resolved_${action.actionId}"),
                )
                when (action.effectiveState) {
                    PersonalActionState.APPROVED_AWAITING_EXECUTE -> PrimaryActionButton(
                        label = if (busy) "상태 재조회 · 실행 중..." else "외부 작업 실행",
                        onClick = onExecute,
                        enabled = canExecute,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("personal_execute_action_${action.actionId}"),
                    )
                    PersonalActionState.OUTCOME_UNCERTAIN -> {
                        Text(
                            text = "다시 실행하지 말고 외부 결과를 먼저 확인하세요.",
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg2,
                        )
                        SecondaryActionButton(
                            label = if (busy) "결과 확인 중..." else "실행 결과 확인",
                            onClick = onReconcile,
                            enabled = canReconcile,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("personal_reconcile_action_${action.actionId}"),
                            icon = DsIcons.Retry,
                        )
                    }
                    else -> Unit
                }
            } else {
                PrimaryActionButton(
                    label = if (busy) "상태 재조회 · 승인 중..." else "생체 확인 후 승인",
                    onClick = onApprove,
                    enabled = canDecide && !busy,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("personal_approve_action_${action.actionId}"),
                    icon = DsIcons.Fingerprint,
                )
                DangerActionButton(
                    label = "거절",
                    onClick = onReject,
                    enabled = canDecide && !busy,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("personal_reject_action_${action.actionId}"),
                    icon = DsIcons.Close,
                )
            }
            if (blockReason != null && !action.effectiveState.isTerminal) {
                Text(
                    text = blockReason,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg2,
                    modifier = Modifier.testTag("personal_action_blocked_${action.actionId}"),
                )
            }
            feedback?.let {
                NoticeBox(
                    title = if (it.isError) "확인 필요" else "처리 안내",
                    body = it.message,
                    tone = if (it.isError) NoticeTone.WARN else NoticeTone.INFO,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("personal_action_feedback_${action.actionId}"),
                )
            }
        }
    }
}

private fun resolvedNotice(state: PersonalActionState): Triple<String, NoticeTone, ImageVector> = when (state) {
    PersonalActionState.SUCCEEDED -> Triple("처리 완료", NoticeTone.INFO, DsIcons.CheckCircle)
    PersonalActionState.APPROVED_AWAITING_EXECUTE -> Triple("승인됨 · 실행 전", NoticeTone.INFO, DsIcons.Info)
    PersonalActionState.CLAIMED -> Triple("실행 중", NoticeTone.INFO, DsIcons.Info)
    PersonalActionState.FAILED_CONFIRMED -> Triple("실행 실패", NoticeTone.DANGER, DsIcons.Warning)
    PersonalActionState.REVOKED -> Triple("철회됨", NoticeTone.WARN, DsIcons.Warning)
    PersonalActionState.REJECTED -> Triple("거절됨", NoticeTone.WARN, DsIcons.Close)
    PersonalActionState.EXPIRED -> Triple("시간 만료", NoticeTone.WARN, DsIcons.Warning)
    PersonalActionState.OUTCOME_UNCERTAIN,
    PersonalActionState.PROPOSED,
    PersonalActionState.PENDING_APPROVAL,
    PersonalActionState.UNKNOWN,
    -> Triple("결과 확인 필요", NoticeTone.WARN, DsIcons.Warning)
}

@Composable
private fun WebHandoffStatusCard(
    state: PersonalAssistantUiState,
    onSessionInputChange: (String) -> Unit,
    onCheckStatus: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val handoff = state.webHandoffStatus
    DsCard(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("personal_web_handoff_card"),
        contentPadding = 16,
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "보호된 직접 웹 로그인",
                    style = MaterialTheme.typography.titleSmall,
                    color = tokens.fg,
                )
                StatusPill(
                    text = handoff.state.labelKo,
                    tone = handoffTone(handoff.state),
                )
            }
            if (!handoff.supportsDirectHandoffOnDevice) {
                NoticeBox(
                    title = "소유자 컴퓨터 화면에서 계속",
                    body = handoff.guidance,
                    icon = DsIcons.Lock,
                    tone = NoticeTone.WARN,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("personal_web_handoff_guidance"),
                )
            }
            if (handoff.siteId.isNotBlank()) {
                KeyValueRow("사이트", handoff.siteId)
            }
            if (handoff.accountId.isNotBlank()) {
                KeyValueRow("계정", handoff.accountId)
            }
            OutlinedTextField(
                value = state.webHandoffSessionInput,
                onValueChange = onSessionInputChange,
                label = { Text("웹 세션 식별자 (선택)") },
                singleLine = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("personal_web_handoff_session_input"),
            )
            SecondaryActionButton(
                label = "서버 인계 상태 다시 확인",
                onClick = onCheckStatus,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("personal_web_handoff_refresh_button"),
                icon = DsIcons.Retry,
            )
        }
    }
}

private fun isConnecting(status: DevicePermissionStatus, loading: Boolean): Boolean =
    loading && status == DevicePermissionStatus.OFFLINE

private fun permissionLabel(status: DevicePermissionStatus, loading: Boolean): String =
    if (isConnecting(status, loading)) "연결 확인 중" else status.labelKo

private fun permissionTone(status: DevicePermissionStatus, loading: Boolean): StatusTone =
    if (isConnecting(status, loading)) StatusTone.IDLE else permissionTone(status)

private fun permissionTone(status: DevicePermissionStatus): StatusTone = when (status) {
    DevicePermissionStatus.GRANTED -> StatusTone.DONE
    DevicePermissionStatus.EMPTY_NO_TARGET -> StatusTone.IDLE
    DevicePermissionStatus.RESTRICTED_LIMITED -> StatusTone.NEEDS
    DevicePermissionStatus.DENIED,
    DevicePermissionStatus.GRANTED_THEN_REVOKED,
    DevicePermissionStatus.OFFLINE,
    -> StatusTone.FAILED
}

private fun actionTone(state: PersonalActionState): StatusTone = when (state) {
    PersonalActionState.SUCCEEDED,
    PersonalActionState.APPROVED_AWAITING_EXECUTE,
    -> StatusTone.DONE
    PersonalActionState.PENDING_APPROVAL,
    PersonalActionState.PROPOSED,
    PersonalActionState.CLAIMED,
    PersonalActionState.OUTCOME_UNCERTAIN,
    -> StatusTone.NEEDS
    PersonalActionState.FAILED_CONFIRMED,
    PersonalActionState.REJECTED,
    PersonalActionState.EXPIRED,
    PersonalActionState.REVOKED,
    -> StatusTone.FAILED
    PersonalActionState.UNKNOWN -> StatusTone.IDLE
}

private fun handoffTone(state: PersonalWebHandoffState): StatusTone = when (state) {
    PersonalWebHandoffState.AUTHENTICATED -> StatusTone.DONE
    PersonalWebHandoffState.HANDOFF_PENDING,
    PersonalWebHandoffState.OWNER_EXCLUSIVE_CONTROL,
    PersonalWebHandoffState.OWNER_HOST_REQUIRED,
    -> StatusTone.NEEDS
    PersonalWebHandoffState.REAUTH_REQUIRED,
    PersonalWebHandoffState.MFA_REQUIRED,
    PersonalWebHandoffState.EXPIRED,
    PersonalWebHandoffState.REVOKED,
    PersonalWebHandoffState.UNAVAILABLE,
    -> StatusTone.FAILED
    PersonalWebHandoffState.UNKNOWN -> StatusTone.IDLE
}
