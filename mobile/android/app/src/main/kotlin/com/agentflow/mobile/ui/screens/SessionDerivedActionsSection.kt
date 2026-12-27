package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionCheckpoint
import com.agentflow.mobile.core.model.SessionDerivedCapabilities
import com.agentflow.mobile.core.model.SessionPromoteGate
import com.agentflow.mobile.core.model.SessionPromoteRequest
import com.agentflow.mobile.core.model.SessionPromoteTarget
import com.agentflow.mobile.core.model.SessionRestoreGate
import com.agentflow.mobile.core.model.SessionRestoreRequest
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

private data class ActionNotice(
    val title: String,
    val detail: String? = null,
    val isError: Boolean = false,
)

private sealed interface CheckpointsState {
    data object Loading : CheckpointsState
    data class Ready(val items: List<SessionCheckpoint>) : CheckpointsState
    data class Failed(val reason: String) : CheckpointsState
}

private sealed interface PromoteContextState {
    data object Loading : PromoteContextState
    data class Ready(
        val capabilities: SessionDerivedCapabilities,
        val sessions: List<ProjectSessionSummary>,
    ) : PromoteContextState
    data class Failed(val reason: String) : PromoteContextState
}

private fun resolveEffectiveScope(hostScope: String?, uiScope: String?): String {
    val hostResolved = MobileScope.fromWire(hostScope)
    val uiResolved = MobileScope.fromWire(uiScope)
    return when {
        hostResolved == MobileScope.MOBILE_READONLY || uiResolved == MobileScope.MOBILE_READONLY ->
            MobileScope.MOBILE_READONLY.wire
        hostResolved != MobileScope.MOBILE_STANDARD || uiResolved != MobileScope.MOBILE_STANDARD ->
            "unknown"
        else -> MobileScope.MOBILE_STANDARD.wire
    }
}

@Composable
internal fun CheckpointRestoreSection(
    host: HostProfile,
    workspace: WorkspaceViewModel,
    session: ProjectSessionSummary,
    isDisconnected: Boolean = false,
    checkpointsAvailable: Boolean? = null,
    refreshKey: Int = 0,
    onRestored: () -> Unit = {},
) {
    val scopeKey = remember(
        host.id,
        host.baseUrl,
        host.environmentId,
        host.pairedAtEpochMs,
        host.scope,
        session.sessionId,
    ) {
        listOf(host.id, host.baseUrl, host.environmentId, host.pairedAtEpochMs.toString(), host.scope, session.sessionId)
    }
    val currentScopeKey by rememberUpdatedState(scopeKey)
    val currentSession by rememberUpdatedState(session)
    val currentOnRestored by rememberUpdatedState(onRestored)
    val coroutine = rememberCoroutineScope()
    val generation = remember { mutableIntStateOf(0) }
    var capabilities by remember(scopeKey, checkpointsAvailable) {
        mutableStateOf(checkpointsAvailable?.let { SessionDerivedCapabilities(supportsCheckpoints = it) })
    }
    var loadState by remember(scopeKey) { mutableStateOf<CheckpointsState>(CheckpointsState.Loading) }
    var refreshNonce by remember(scopeKey) { mutableIntStateOf(0) }
    var pending by remember(scopeKey) { mutableStateOf<SessionCheckpoint?>(null) }
    var restoring by remember(scopeKey) { mutableStateOf(false) }
    var notice by remember(scopeKey) { mutableStateOf<ActionNotice?>(null) }

    DisposableEffect(scopeKey) {
        onDispose { generation.intValue += 1 }
    }

    val resolvedCaps = checkpointsAvailable?.let { SessionDerivedCapabilities(supportsCheckpoints = it) } ?: capabilities
    val blockReason = resolvedCaps?.let { SessionRestoreGate.blockReasonKo(host.scope, it, isDisconnected, session) }
    val isBlocked = blockReason != null

    LaunchedEffect(
        scopeKey,
        isDisconnected,
        checkpointsAvailable,
        isBlocked,
        session.status,
        session.updatedAt,
        refreshNonce,
        refreshKey,
    ) {
        val capturedScopeKey = scopeKey
        val capturedSessionId = session.sessionId
        if (isDisconnected) {
            loadState = CheckpointsState.Failed("서버 연결이 끊겨 파일을 되돌릴 수 없어요.")
            return@LaunchedEffect
        }
        val activeCaps = if (checkpointsAvailable != null) {
            SessionDerivedCapabilities(supportsCheckpoints = checkpointsAvailable)
        } else {
            loadState = CheckpointsState.Loading
            val ctxResult = workspace.sessionDerivedContext(host)
            if (currentScopeKey != capturedScopeKey) return@LaunchedEffect
            val ctx = ctxResult.getOrNull()
            if (ctx == null) {
                loadState = CheckpointsState.Failed(
                    ctxResult.exceptionOrNull()?.message?.takeIf { it.isNotBlank() }
                        ?: "체크포인트 지원 여부를 확인하지 못했어요.",
                )
                return@LaunchedEffect
            }
            ctx.capabilities
        }
        capabilities = activeCaps
        if (SessionRestoreGate.blockReasonKo(host.scope, activeCaps, isDisconnected, currentSession) != null) {
            loadState = CheckpointsState.Ready(emptyList())
            return@LaunchedEffect
        }
        loadState = CheckpointsState.Loading
        val cpResult = workspace.sessionCheckpoints(host, capturedSessionId)
        if (currentScopeKey != capturedScopeKey) return@LaunchedEffect
        loadState = cpResult.fold(
            onSuccess = { items ->
                CheckpointsState.Ready(items.filter { it.sessionId == capturedSessionId }.sortedByDescending { it.index })
            },
            onFailure = { error ->
                CheckpointsState.Failed(error.message?.takeIf { it.isNotBlank() } ?: "체크포인트 목록을 불러오지 못했어요.")
            },
        )
    }

    fun confirmRestore(checkpoint: SessionCheckpoint) {
        if (restoring) return
        if (checkpoint.sessionId != currentSession.sessionId) {
            pending = null
            notice = ActionNotice(
                title = "복구 오류",
                detail = "선택한 대화가 바뀌어 되돌리기를 취소했어요. 다시 확인해 주세요.",
                isError = true,
            )
            return
        }
        val block = SessionRestoreGate.blockReasonKo(host.scope, resolvedCaps, isDisconnected, currentSession)
        if (block != null) {
            pending = null
            notice = ActionNotice(title = "복구 오류", detail = block, isError = true)
            return
        }
        val capturedGeneration = ++generation.intValue
        val capturedScopeKey = scopeKey
        val capturedSessionId = checkpoint.sessionId
        pending = null
        restoring = true
        notice = null
        coroutine.launch {
            try {
                val result = workspace.restoreSessionFiles(
                    host = host,
                    sessionId = capturedSessionId,
                    request = SessionRestoreRequest.forIndex(checkpoint.index),
                )
                if (currentScopeKey != capturedScopeKey || generation.intValue != capturedGeneration) return@launch
                result.onSuccess { outcome ->
                    notice = ActionNotice(
                        title = "복구 완료",
                        detail = SessionRestoreGate.successMessageKo(outcome),
                        isError = false,
                    )
                    refreshNonce++
                    currentOnRestored()
                }.onFailure { error ->
                    notice = ActionNotice(
                        title = "복구 오류",
                        detail = error.message?.takeIf { it.isNotBlank() } ?: "되돌리기 실패",
                        isError = true,
                    )
                }
            } catch (ce: CancellationException) {
                throw ce
            } finally {
                if (currentScopeKey == capturedScopeKey && generation.intValue == capturedGeneration) {
                    restoring = false
                }
            }
        }
    }

    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier.fillMaxWidth().testTag("checkpoint-restore-section"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        SectionLabel("체크포인트 되돌리기")
        when {
            isDisconnected -> {
                NaraNote(
                    title = "서버 연결이 끊겨 파일을 되돌릴 수 없어요.",
                    modifier = Modifier.testTag("checkpoint-restore-blocked-note"),
                )
            }
            blockReason != null -> {
                NaraNote(
                    title = blockReason,
                    modifier = Modifier.testTag("checkpoint-restore-blocked-note"),
                )
            }
            loadState is CheckpointsState.Loading -> {
                Text(
                    "체크포인트 목록 불러오는 중",
                    color = tokens.fg3,
                    modifier = Modifier.testTag("checkpoint-restore-loading"),
                )
            }
            loadState is CheckpointsState.Failed -> {
                val reason = (loadState as CheckpointsState.Failed).reason
                NaraNote(
                    title = "체크포인트 목록을 불러오지 못했어요",
                    reason = reason,
                    isError = true,
                    actionLabel = "다시 시도",
                    onAction = { refreshNonce++ },
                    modifier = Modifier.testTag("checkpoint-restore-failed-note"),
                )
            }
            loadState is CheckpointsState.Ready -> {
                val items = (loadState as CheckpointsState.Ready).items
                if (items.isEmpty()) {
                    NaraNote(
                        title = "되돌릴 체크포인트가 아직 없어요.",
                        modifier = Modifier.testTag("checkpoint-restore-empty-note"),
                    )
                } else {
                    items.forEach { checkpoint ->
                        DsCard(
                            modifier = Modifier.fillMaxWidth().testTag("checkpoint-item-${checkpoint.index}"),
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
                                    Text(
                                        "체크포인트 #${checkpoint.index}",
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = tokens.fg,
                                    )
                                    Text(
                                        listOfNotNull(checkpoint.shortCommit, checkpoint.createdAt).joinToString(" · "),
                                        style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                                        color = tokens.fg3,
                                    )
                                }
                                SecondaryActionButton(
                                    label = if (restoring) "처리 중…" else "되돌리기",
                                    onClick = { pending = checkpoint },
                                    enabled = !restoring,
                                    modifier = Modifier.testTag("checkpoint-restore-button-${checkpoint.index}"),
                                )
                            }
                        }
                    }
                }
            }
        }
        notice?.let { current ->
            NaraNote(
                title = current.title,
                reason = current.detail,
                isError = current.isError,
                actionLabel = "닫기",
                onAction = { notice = null },
                modifier = Modifier.testTag("checkpoint-restore-notice"),
            )
        }
    }

    pending?.let { target ->
        NaraAlert(
            spec = NaraAlertSpec(
                title = "파일 되돌리기 확인",
                body = "체크포인트 #${target.index} (${target.shortCommit}) 시점으로 작업 파일을 되돌릴까요?\n이 체크포인트 이후의 파일 변경 사항이 사라집니다. 대화 메시지는 되돌리지 않아요.",
                confirmLabel = "되돌리기",
                cancelLabel = "취소",
                onConfirm = { confirmRestore(target) },
                onDismiss = { pending = null },
            ),
            onConfirm = { confirmRestore(target) },
            onDismiss = { pending = null },
            modifier = Modifier.testTag("checkpoint-restore-dialog"),
        )
    }
}

@Composable
internal fun WorkspacePromoteSection(
    host: HostProfile,
    workspace: WorkspaceViewModel,
    scope: String,
    online: Boolean,
    promoteAvailable: Boolean? = null,
    everydaySessions: List<ProjectSessionSummary>? = null,
) {
    val effectiveScope = remember(host.scope, scope) { resolveEffectiveScope(host.scope, scope) }
    val scopeKey = remember(
        host.id,
        host.baseUrl,
        host.environmentId,
        host.pairedAtEpochMs,
        effectiveScope,
        online,
    ) {
        listOf(host.id, host.baseUrl, host.environmentId, host.pairedAtEpochMs.toString(), effectiveScope, online.toString())
    }
    val currentScopeKey by rememberUpdatedState(scopeKey)
    val coroutine = rememberCoroutineScope()
    val generation = remember { mutableIntStateOf(0) }
    var refreshNonce by remember(scopeKey) { mutableIntStateOf(0) }
    var contextState by remember(scopeKey) { mutableStateOf<PromoteContextState>(PromoteContextState.Loading) }
    var selectedSessionId by remember(scopeKey) { mutableStateOf<String?>(null) }
    var activeTarget by remember(scopeKey) { mutableStateOf<SessionPromoteTarget?>(null) }
    var notice by remember(scopeKey) { mutableStateOf<ActionNotice?>(null) }

    DisposableEffect(scopeKey) {
        onDispose { generation.intValue += 1 }
    }

    LaunchedEffect(scopeKey, promoteAvailable, everydaySessions, refreshNonce) {
        if (!online) {
            contextState = PromoteContextState.Ready(SessionDerivedCapabilities(), emptyList())
            return@LaunchedEffect
        }
        if (refreshNonce == 0 && promoteAvailable != null && everydaySessions != null) {
            val caps = SessionDerivedCapabilities(supportsPromote = promoteAvailable)
            if (selectedSessionId == null || everydaySessions.none { it.sessionId == selectedSessionId }) {
                selectedSessionId = everydaySessions.firstOrNull()?.sessionId
            }
            contextState = PromoteContextState.Ready(caps, everydaySessions)
            return@LaunchedEffect
        }
        val capturedScopeKey = scopeKey
        contextState = PromoteContextState.Loading
        val result = workspace.sessionDerivedContext(host)
        if (currentScopeKey != capturedScopeKey) return@LaunchedEffect
        contextState = result.fold(
            onSuccess = { ctx ->
                if (selectedSessionId == null || ctx.everydaySessions.none { it.sessionId == selectedSessionId }) {
                    selectedSessionId = ctx.everydaySessions.firstOrNull()?.sessionId
                }
                PromoteContextState.Ready(ctx.capabilities, ctx.everydaySessions)
            },
            onFailure = { error ->
                PromoteContextState.Failed(error.message?.takeIf { it.isNotBlank() } ?: "승격 정보를 불러오지 못했어요.")
            },
        )
    }

    fun promote(
        session: ProjectSessionSummary,
        target: SessionPromoteTarget,
        capabilities: SessionDerivedCapabilities,
    ) {
        if (activeTarget != null) return
        val block = SessionPromoteGate.blockReasonKo(effectiveScope, capabilities, !online, session)
        if (block != null) {
            notice = ActionNotice(title = "저장하지 못했어요", detail = block, isError = true)
            return
        }
        val capturedGeneration = ++generation.intValue
        val capturedScopeKey = scopeKey
        activeTarget = target
        notice = null
        coroutine.launch {
            try {
                val result = workspace.promoteSession(
                    host = host,
                    sessionId = session.sessionId,
                    request = SessionPromoteRequest(target = target),
                )
                if (currentScopeKey != capturedScopeKey || generation.intValue != capturedGeneration) return@launch
                result.onSuccess { outcome ->
                    val (title, detail) = SessionPromoteGate.successMessageKo(outcome)
                    notice = ActionNotice(title = title, detail = detail, isError = false)
                }.onFailure { error ->
                    notice = ActionNotice(
                        title = "저장하지 못했어요",
                        detail = error.message?.takeIf { it.isNotBlank() } ?: "서버에 저장하지 못했어요.",
                        isError = true,
                    )
                }
            } catch (ce: CancellationException) {
                throw ce
            } finally {
                if (currentScopeKey == capturedScopeKey && generation.intValue == capturedGeneration) {
                    activeTarget = null
                }
            }
        }
    }

    Column(
        modifier = Modifier.fillMaxWidth().testTag("project-promote-section"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        SectionLabel("서버로 승격")
        when (val state = contextState) {
            PromoteContextState.Loading -> {
                Text(
                    "승격 가능한 일상 대화 확인 중",
                    color = AgentFlowTokens.colors.fg3,
                    modifier = Modifier.testTag("project-promote-loading"),
                )
            }
            is PromoteContextState.Failed -> {
                NaraNote(
                    title = "승격 정보를 불러오지 못했어요",
                    reason = state.reason,
                    isError = true,
                    actionLabel = "다시 시도",
                    onAction = { refreshNonce++ },
                    modifier = Modifier.testTag("project-promote-load-failed"),
                )
            }
            is PromoteContextState.Ready -> {
                val selected = state.sessions.firstOrNull { it.sessionId == selectedSessionId }
                    ?: state.sessions.firstOrNull()
                val block = SessionPromoteGate.blockReasonKo(effectiveScope, state.capabilities, !online, selected)
                if (block != null) {
                    NaraNote(
                        title = block,
                        modifier = Modifier.testTag("project-promote-blocked-note"),
                    )
                } else if (selected != null) {
                    if (state.sessions.size > 1) {
                        WorkspaceChoices(
                            options = state.sessions,
                            current = selected,
                            label = { it.title.ifBlank { "제목 없는 대화" } },
                            choose = {
                                if (activeTarget == null) {
                                    selectedSessionId = it.sessionId
                                    notice = null
                                }
                            },
                            modifier = Modifier.testTag("project-promote-session-picker"),
                        )
                    } else {
                        Text(
                            "대상 대화: ${selected.title.ifBlank { "제목 없는 대화" }}",
                            style = MaterialTheme.typography.bodySmall,
                            color = AgentFlowTokens.colors.fg2,
                            modifier = Modifier.testTag("project-promote-target-title"),
                        )
                    }
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        SecondaryActionButton(
                            label = if (activeTarget == SessionPromoteTarget.NOTE) "저장 중…" else "노트로 저장",
                            onClick = { promote(selected, SessionPromoteTarget.NOTE, state.capabilities) },
                            enabled = activeTarget == null,
                            modifier = Modifier.testTag("project-promote-note-button"),
                        )
                        SecondaryActionButton(
                            label = if (activeTarget == SessionPromoteTarget.PRD) "저장 중…" else "PRD로 저장",
                            onClick = { promote(selected, SessionPromoteTarget.PRD, state.capabilities) },
                            enabled = activeTarget == null,
                            modifier = Modifier.testTag("project-promote-prd-button"),
                        )
                    }
                }
            }
        }
        notice?.let { current ->
            NaraNote(
                title = current.title,
                reason = current.detail,
                isError = current.isError,
                actionLabel = "닫기",
                onAction = { notice = null },
                modifier = Modifier.testTag("project-promote-notice"),
            )
        }
    }
}
