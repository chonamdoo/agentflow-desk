package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraNum
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.naraFocusBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.CompletionCheckUsage
import com.agentflow.mobile.core.model.ComposerUsage
import java.text.NumberFormat
import kotlin.math.roundToInt

internal data class CompactionPolicyUiAction(
    val canEdit: Boolean,
    val blockedReason: String?,
    val isSaving: Boolean,
    val noticeMessage: String?,
    val errorMessage: String?,
    val revision: Long = 0L,
    val onSave: (mode: String, thresholdPercent: Int?) -> Unit,
)

internal val LocalCompactionPolicyAction = compositionLocalOf<CompactionPolicyUiAction?> { null }

internal data class ComposerUsageSource(
    val hostId: String,
    val baseUrl: String,
    val pairedAt: Long,
    val readChecks: suspend (String) -> Result<CompletionCheckUsage?> = { Result.success(null) },
    val read: suspend (String) -> Result<ComposerUsage>,
)

internal val LocalComposerUsage = compositionLocalOf<ComposerUsageSource?> { null }

@Composable
internal fun rememberComposerReading(source: ComposerUsageSource, id: String, busy: Boolean): ComposerUsageState {
    val scope = ComposerUsageScope(source.hostId, source.baseUrl, source.pairedAt, id)
    val state = remember(scope) { ComposerUsageState(scope) }
    LaunchedEffect(scope, busy) {
        if (!busy || state.reading == null) state.refresh(source.read)
    }
    return state
}

@Composable
internal fun ComposerContextButton(
    source: ComposerUsageSource,
    id: String,
    busy: Boolean,
    state: ComposerUsageState = rememberComposerReading(source, id, busy),
) {
    val colors = AgentFlowTokens.colors
    var expanded by remember(state) { mutableStateOf(false) }
    val compactionPolicyRevision = LocalCompactionPolicyAction.current?.revision ?: 0L
    var lastSyncedRevision by remember(state) { mutableLongStateOf(compactionPolicyRevision) }
    LaunchedEffect(state, expanded, compactionPolicyRevision) {
        if (expanded || compactionPolicyRevision != lastSyncedRevision) {
            state.refresh(source.read)
            lastSyncedRevision = compactionPolicyRevision
        }
    }
    val reading = state.reading ?: return
    val current = reading.usage
    val percent = current.percent?.takeIf { it.isFinite() && it >= 0.0 }
    val label = percent?.let { it.roundToInt().toString() + "%" } ?: "미확인"
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .sizeIn(minHeight = AgentFlowComponentSize.controlMd)
            .testTag("composer-usage")
            .semantics { contentDescription = "컨텍스트 $label" }
            .naraFocusBorder(focused, shape)
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
            ) {
                expanded = true
            }
            .padding(horizontal = AgentFlowSpacing.s3u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(contentAlignment = Alignment.Center) {
            CircularProgressIndicator(
                progress = { ((percent ?: 0.0) / 100).toFloat().coerceIn(0f, 1f) },
                modifier = Modifier.size(AgentFlowComponentSize.iconLg).clearAndSetSemantics {},
                color = colors.ring,
                trackColor = colors.line2,
                strokeWidth = AgentFlowBorder.thick,
            )
            if (percent == null) {
                Box(
                    Modifier
                        .size(AgentFlowSpacing.s2u, AgentFlowBorder.thick)
                        .background(colors.fg2, CircleShape)
                        .testTag("composer-usage-unknown"),
                )
            }
        }
        Text("컨텍스트", Modifier.weight(1f).clearAndSetSemantics {}, color = colors.fg, style = MaterialTheme.typography.bodyLarge)
        if (percent != null) {
            Text(
                label,
                modifier = Modifier.clearAndSetSemantics {},
                color = colors.fg2,
                style = MaterialTheme.typography.labelMedium,
            )
        }
    }
    if (expanded) {
        NaraSheet(
            title = "컨텍스트 · $label",
            sheetId = "composer-usage:$id",
            onDismiss = { expanded = false },
        ) {
            val format = NumberFormat.getIntegerInstance()
            val compaction = current.compaction
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f, fill = false)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                NaraNum(
                    label = "사용 비율",
                    value = if (percent != null) percent.roundToInt().toString() else null,
                    unit = if (percent != null) "%" else "",
                    limitRatio = percent?.let { (it / 100.0).toFloat() },
                    comparison = if (reading.stale) "이전 사용량 표시 중" else null,
                    state = when {
                        percent == null -> NaraLoadState.EMPTY
                        reading.stale -> NaraLoadState.OFFLINE
                        else -> NaraLoadState.READY
                    },
                )
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    if (reading.stale) Text("새로고침하지 못해 이전 사용량을 표시합니다.", color = colors.fg2)
                    Text("사용한 토큰  " + (current.used?.let(format::format) ?: "—"), color = colors.fg2)
                    Text("남은 토큰  " + (current.remaining?.let(format::format) ?: "—"), color = colors.fg2)
                    Text("전체 토큰  " + (current.capacity?.let(format::format) ?: "—"), color = colors.fg2)
                    Text("모델  " + (current.model ?: "미확인"), color = colors.fg2)
                    Text("조기 압축 주체  " + compactionOwnerLabel(compaction?.owner ?: current.compactionOwner), color = colors.fg2)
                    if (compaction != null) {
                        Text(
                            "압축 횟수  전체 ${compaction.totalCompactCount}회 (자동 ${compaction.autoCompactCount} · 수동 ${compaction.manualCompactCount})",
                            color = colors.fg2,
                        )
                        val splitStatus = when (compaction.countStatus?.lowercase()) {
                            "exact" -> ""
                            "partial" -> " · 일부만 집계됨"
                            "unknown" -> " · 세부 구분 미확인"
                            else -> ""
                        }
                        Text(
                            "자동 압축 구분  Desk ${compaction.deskCompactCount} · 프로바이더 ${compaction.providerCompactCount}$splitStatus",
                            color = colors.fg3,
                            style = MaterialTheme.typography.bodySmall,
                        )
                        val thresholdText = when {
                            compaction.thresholdPercent != null && compaction.thresholdTokens != null ->
                                "${compaction.thresholdPercent}% (${format.format(compaction.thresholdTokens)} 토큰)"
                            compaction.thresholdPercent != null -> "${compaction.thresholdPercent}%"
                            compaction.thresholdTokens != null -> "${format.format(compaction.thresholdTokens)} 토큰"
                            else -> "미설정"
                        }
                        Text("자동 압축 임계치  $thresholdText", color = colors.fg2)
                        Text(
                            "적용 출처  ${compactionSourceLabel(compaction.source)}" +
                                (compaction.inheritedFrom?.let { " (상속: $it)" } ?: ""),
                            color = colors.fg3,
                            style = MaterialTheme.typography.bodySmall,
                        )
                        compaction.wouldTrigger?.let { trigger ->
                            Text(
                                if (trigger) "지금 자동 압축 기준을 넘었어요." else "아직 자동 압축 기준 아래예요.",
                                color = if (trigger) colors.needs else colors.fg3,
                                style = MaterialTheme.typography.bodySmall,
                            )
                        }
                        compaction.idle?.let { idle ->
                            val minUsedPart = idle.minUsedPercent?.let { "최소 ${it}%" } ?: "최소 기준 미설정"
                            Text(
                                "쉬는 시간 압축  $minUsedPart · 실행 ${idle.idleCompactCount}회" +
                                    (idle.blockedReason?.let { " · 보류: $it" } ?: ""),
                                color = colors.fg3,
                                style = MaterialTheme.typography.bodySmall,
                            )
                        }
                    }
                    LocalCompactionPolicyAction.current?.let { policyAction ->
                        HorizontalDivider(color = colors.line)
                        val initialMode = when (compaction?.source?.lowercase()) {
                            "session_override", "custom" -> "custom"
                            "provider", "session_provider_delegation" -> "provider"
                            else -> "inherit"
                        }
                        var selectedMode by remember(state, initialMode) { mutableStateOf(initialMode) }
                        var thresholdInput by remember(state, compaction?.thresholdPercent) {
                            mutableStateOf(compaction?.thresholdPercent?.toString() ?: "75")
                        }
                        val parsedThreshold = thresholdInput.trim().toIntOrNull()
                        val thresholdValid = selectedMode != "custom" || (parsedThreshold != null && parsedThreshold in 1..100)
                        Text("자동 압축 정책", style = MaterialTheme.typography.titleSmall, color = colors.fg)
                        Row(
                            modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        ) {
                            FilterPill(
                                label = "기본값",
                                selected = selectedMode == "inherit",
                                onClick = { if (policyAction.canEdit) selectedMode = "inherit" },
                            )
                            FilterPill(
                                label = "프로바이더",
                                selected = selectedMode == "provider",
                                onClick = { if (policyAction.canEdit) selectedMode = "provider" },
                            )
                            FilterPill(
                                label = "직접 지정",
                                selected = selectedMode == "custom",
                                onClick = { if (policyAction.canEdit) selectedMode = "custom" },
                            )
                        }
                        if (selectedMode == "custom") {
                            OutlinedTextField(
                                value = thresholdInput,
                                onValueChange = { raw -> thresholdInput = raw.filter(Char::isDigit).take(3) },
                                label = { Text("임계치 (1~100%)") },
                                singleLine = true,
                                enabled = policyAction.canEdit && !policyAction.isSaving,
                                isError = !thresholdValid,
                                modifier = Modifier.fillMaxWidth().testTag("compaction-threshold-input"),
                            )
                        }
                        policyAction.blockedReason?.let { reason ->
                            Text(reason, style = MaterialTheme.typography.bodySmall, color = colors.fg3)
                        }
                        policyAction.noticeMessage?.let { msg ->
                            NoticeBox("저장됨", msg, emphasized = false)
                        }
                        policyAction.errorMessage?.let { err ->
                            NoticeBox("저장 실패", err, tone = NoticeTone.DANGER)
                        }
                        PrimaryActionButton(
                            label = if (policyAction.isSaving) "저장 중…" else "압축 정책 저장",
                            onClick = {
                                policyAction.onSave(
                                    selectedMode,
                                    if (selectedMode == "custom") parsedThreshold else null,
                                )
                            },
                            enabled = policyAction.canEdit && !policyAction.isSaving && thresholdValid,
                            modifier = Modifier.fillMaxWidth().testTag("compaction-policy-save-button"),
                        )
                    }
                }
            }
        }
    }
}

private fun compactionOwnerLabel(owner: String?): String = when (owner?.lowercase()) {
    null -> "미확인"
    "session" -> "이 세션"
    "user", "global" -> "전역 사용자 설정"
    "desk" -> "Nara 직접 관리"
    "provider" -> "제공자 기본 정책"
    else -> owner
}

private fun compactionSourceLabel(source: String?): String = when (source?.lowercase()) {
    null -> "미확인"
    "session_override", "custom" -> "이 세션 직접 지정"
    "session_provider_delegation" -> "프로바이더에 위임"
    "global", "user", "user_setting" -> "전역 사용자 설정"
    "provider", "provider_default" -> "프로바이더 기본 (상속)"
    "default", "role_default" -> "기본 정책"
    "desk_bot_threshold", "desk_bot_window", "bot" -> "봇 대화 기본"
    else -> source
}
