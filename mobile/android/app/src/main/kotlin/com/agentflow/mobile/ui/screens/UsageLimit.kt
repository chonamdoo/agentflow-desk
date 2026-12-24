package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.DsSwitch
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.viewmodel.LimitStop
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import com.agentflow.mobile.viewmodel.resumesAfterLimit
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.temporal.ChronoUnit
import java.util.Locale
import kotlinx.coroutines.launch

internal const val USAGE_LIMIT_NOTICE = true

private const val LONGEST_WAIT_MS = 8L * 24 * 60 * 60 * 1_000

data class UsageLimitUi(
    val nowMs: Long,
    val resetsAtEpochMs: Long?,
    val resumesItself: Boolean?,
    val canPickAccount: Boolean,
    val resetsAt: String? = null,
    val onOpenSettings: () -> Unit,
)

internal fun usageLimitTitle(providers: ProviderDirectory, provider: String?): String {
    val name = provider?.trim()?.takeIf { it.isNotEmpty() }?.let { providers.nameOf(it) }.orEmpty()
    return if (name.isEmpty()) "사용 한도가 찼어요" else "$name 사용 한도가 찼어요"
}

internal fun usageLimitReset(
    nowMs: Long,
    resetsAtMs: Long?,
    written: String? = null,
    zone: ZoneId = ZoneId.systemDefault(),
): String {
    if (resetsAtMs == null) {
        val asSent = written?.trim()?.takeIf { it.isNotEmpty() } ?: return "다시 쓸 수 있는 시각을 확인하지 못했어요."
        return "다시 쓸 수 있는 시각: $asSent."
    }
    if (resetsAtMs <= nowMs) return "다시 쓸 수 있는 시각이 지났어요."
    val reset = Instant.ofEpochMilli(resetsAtMs).atZone(zone)
    val today = Instant.ofEpochMilli(nowMs).atZone(zone).toLocalDate()
    val day = when (ChronoUnit.DAYS.between(today, reset.toLocalDate())) {
        0L -> "오늘"
        1L -> "내일"
        else -> "${reset.monthValue}월 ${reset.dayOfMonth}일"
    }
    return "$day ${DateTimeFormatter.ofPattern("HH:mm", Locale.KOREA).format(reset)}에 다시 쓸 수 있어요."
}

internal fun usageLimitBody(limit: UsageLimitUi, zone: ZoneId = ZoneId.systemDefault()): String {
    val resetsAt = limit.resetsAtEpochMs
    val wait = resetsAt?.minus(limit.nowMs)
    val next = when {
        limit.resumesItself == false -> {
            val send = if (wait != null && wait > 0) "그 뒤에 직접 다시 보내 주세요." else "한도가 풀리면 직접 다시 보내 주세요."
            "$send 지금 설정을 켜도 이미 멈춘 대화는 이어지지 않아요."
        }
        wait != null && wait > LONGEST_WAIT_MS -> "그 뒤에 직접 다시 보내 주세요."
        limit.resumesItself == true && wait != null && wait > 0 ->
            "컴퓨터에서 AgentFlow를 켜 두면 한도가 풀린 뒤 이 대화를 이어서 해요. 이어지지 않으면 직접 다시 보내 주세요."
        else -> "한도가 풀린 뒤에도 멈춰 있으면 직접 다시 보내 주세요."
    }
    val account = if (limit.canPickAccount) {
        "다른 계정으로 하려면 한도 설정의 연결 계정에서 고른 뒤, 프로젝트의 새 작업으로 새 대화를 시작하세요."
    } else {
        null
    }
    return listOfNotNull(usageLimitReset(limit.nowMs, resetsAt, limit.resetsAt, zone), next, account).joinToString(" ")
}

internal fun canStartWithAnotherAccount(
    accounts: AccountFailoverUiState,
    provider: String?,
    project: RegisteredProject?,
    providers: ProviderDirectory = ProviderDirectory(),
): Boolean {
    if (project == null) return false
    val projectProvider = project.defaultProvider
    val limited = providers.idOf(provider) ?: return false
    val startsWithPick = if (projectProvider == null) {
        accounts.selectedNewChatAccounts.keys.all { it == limited }
    } else {
        providers.idOf(projectProvider) == limited
    }
    return accounts.allowConversationAccountSwitch && startsWithPick &&
        accounts.slices.any { slice -> slice.provider == limited && slice.allAccounts.count { it.isVerified } > 1 }
}

@Composable
internal fun rememberUsageLimit(
    host: HostProfile?,
    sessionId: String,
    stoppedByLimit: Boolean,
    stop: LimitStop?,
    nowMs: Long,
    canPickAccount: Boolean,
    workspace: WorkspaceViewModel,
    loadAccounts: () -> Unit,
    onOpenSettings: () -> Unit,
    on: Boolean = USAGE_LIMIT_NOTICE,
): UsageLimitUi? {
    var resumesNow by remember(host, sessionId) { mutableStateOf<Boolean?>(null) }
    LaunchedEffect(host, sessionId, stoppedByLimit) {
        if (on && stoppedByLimit && host != null) {
            loadAccounts()
            resumesNow = workspace.limitRetry(host).getOrNull()
        }
    }
    if (!on) return null
    return UsageLimitUi(
        nowMs = nowMs,
        resetsAtEpochMs = stop?.resetsAtEpochMs,
        resumesItself = resumesAfterLimit(stop?.resumedWhenStopped, resumesNow),
        canPickAccount = canPickAccount,
        resetsAt = stop?.resetsAt,
        onOpenSettings = onOpenSettings,
    )
}

@Composable
internal fun UsageLimitCard(provider: String?, limit: UsageLimitUi, serverText: String = "") {
    val tokens = AgentFlowTokens.colors
    var showText by rememberSaveable { mutableStateOf(false) }
    DsCard(modifier = Modifier.testTag("usage-limit-card")) {
        StatusPill("멈춤", StatusTone.NEEDS)
        Text(usageLimitTitle(LocalProviderDirectory.current, provider), style = MaterialTheme.typography.titleMedium, color = tokens.fg)
        Text(usageLimitBody(limit), style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
        if (serverText.isNotBlank()) {
            TextButton(
                onClick = { showText = !showText },
                modifier = Modifier.semantics { stateDescription = if (showText) "펼쳐짐" else "접힘" },
            ) { Text("서버 오류 글") }
            if (showText) {
                SelectionContainer { Text(serverText, style = MaterialTheme.typography.bodySmall, color = tokens.fg2) }
            }
        }
        SecondaryActionButton(
            label = "한도 설정",
            onClick = limit.onOpenSettings,
            modifier = Modifier.testTag("usage-limit-settings"),
        )
    }
}

@Composable
internal fun LimitNoticeDialog(
    notice: DeskRealtimeEvent.ProviderLimitReached,
    nowMs: Long,
    hasCard: Boolean,
    onOpenSettings: () -> Unit,
    onDismiss: () -> Unit,
    providers: ProviderDirectory = LocalProviderDirectory.current,
) {
    val reset = usageLimitReset(nowMs, notice.resetsAtEpochMs, notice.resetsAt)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(usageLimitTitle(providers, notice.provider)) },
        text = {
            Text(
                if (hasCard) "$reset 멈춘 대화를 열면 어떻게 이어지는지 볼 수 있어요." else reset,
                style = MaterialTheme.typography.bodyMedium,
                color = AgentFlowTokens.colors.fg2,
            )
        },
        confirmButton = { TextButton(onClick = onOpenSettings) { Text("한도 설정") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("닫기") } },
    )
}

private fun accountSwitchLine(writable: Boolean, accounts: AccountFailoverUiState): String = when {
    !writable -> "이 기기는 보기만 할 수 있어서 새 대화에 쓸 계정을 고를 수 없어요."
    accounts.allowConversationAccountSwitch -> "켜져 있어요. 아래 연결 계정에서 고른 계정은 새로 만드는 대화에 한 번만 써요."
    accounts.isLoading -> "계정 설정을 확인하는 중이에요."
    accounts.errorMessage != null -> "계정 설정을 확인하지 못했어요."
    else -> "컴퓨터의 AgentFlow 설정에서 켜면 새 대화에 쓸 계정을 여기서 고를 수 있어요."
}

@Composable
internal fun UsageLimitSettings(
    host: HostProfile,
    workspace: WorkspaceViewModel,
    writable: Boolean,
    accounts: AccountFailoverUiState,
) {
    key(host) {
        var resumes by remember { mutableStateOf<Boolean?>(null) }
        var failure by remember { mutableStateOf<String?>(null) }
        var attempt by remember { mutableIntStateOf(0) }
        var saving by remember { mutableStateOf(false) }
        val scope = rememberCoroutineScope()
        LaunchedEffect(attempt) {
            workspace.limitRetry(host)
                .onSuccess { resumes = it; failure = null }
                .onFailure { failure = it.message }
        }
        Column(Modifier.fillMaxWidth().testTag("usage-limit-settings-section")) {
            SectionLabel("한도가 찼을 때")
            failure?.let { message ->
                NoticeBox(
                    "한도 설정을 확인해 주세요",
                    message,
                    Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                    tone = NoticeTone.WARN,
                )
                SettingsRow("다시 확인", onClick = { attempt += 1 })
            }
            resumes?.let { enabled ->
                SettingsRow(
                    "한도가 풀리면 이어서 하기",
                    subtitle = "컴퓨터에서 AgentFlow를 켜 두면 한도가 풀린 뒤 같은 계정으로 이어서 해요. 이미 멈춘 대화에는 적용되지 않아요.",
                    trailing = {
                        DsSwitch(
                            checked = enabled,
                            onCheckedChange = { wanted ->
                                saving = true
                                scope.launch {
                                    try {
                                        workspace.changeLimitRetry(host, wanted)
                                            .onSuccess { resumes = it; failure = null }
                                            .onFailure { failure = it.message }
                                    } finally {
                                        saving = false
                                    }
                                }
                            },
                            modifier = Modifier.testTag("usage-limit-resume-switch")
                                .semantics { contentDescription = "한도가 풀리면 이어서 하기" },
                            enabled = writable && !saving,
                        )
                    },
                )
            }
            if (!writable) SettingsRow("보기 전용", subtitle = "이 기기는 보기만 할 수 있어요. 바꾸려면 승인·검토 권한으로 다시 연결해 주세요.")
            SettingsRow("휴대폰에서 계정 바꾸기", subtitle = accountSwitchLine(writable, accounts))
            Text(
                "다른 계정이나 유료 API로 저절로 바꾸지 않아요. 바꿀 계정은 직접 골라요.",
                style = MaterialTheme.typography.bodySmall,
                color = AgentFlowTokens.colors.fg3,
            )
        }
    }
}
