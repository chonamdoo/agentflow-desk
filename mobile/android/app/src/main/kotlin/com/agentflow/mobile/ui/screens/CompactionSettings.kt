package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.DsSwitch
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.repository.CompactionChange
import com.agentflow.mobile.domain.repository.CompactionPolicy
import com.agentflow.mobile.domain.repository.IdleCompaction
import com.agentflow.mobile.ui.components.SheetHeaderBar
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.coroutines.launch

private enum class CompactionEditor { AUTO, IDLE }

private val AUTO_PRESETS = listOf(40, 50, 75, 85)
private val IDLE_PRESETS = listOf(40, 50, 75, 90)

private const val READONLY_DEVICE = "이 기기는 보기만 할 수 있어요. 바꾸려면 승인·검토 권한으로 다시 연결해 주세요."
private const val UNCONFIRMED_CONNECTION = "컴퓨터 연결을 확인한 뒤 바꿀 수 있어요."

@Composable
internal fun CompactionSettings(host: HostProfile, workspace: WorkspaceViewModel, writable: Boolean, reachable: Boolean = true) {
    key(host) {
        var policy by remember { mutableStateOf<CompactionPolicy?>(null) }
        var failure by remember { mutableStateOf<String?>(null) }
        var attempt by remember { mutableIntStateOf(0) }
        var saving by remember { mutableStateOf(false) }
        var editor by rememberSaveable { mutableStateOf<CompactionEditor?>(null) }
        val scope = rememberCoroutineScope()
        val owner = MobileScope.isMobileOwner(host.scope)
        val blocked = when {
            !owner -> READONLY_DEVICE
            !writable || !reachable -> UNCONFIRMED_CONNECTION
            else -> null
        }
        LaunchedEffect(attempt, reachable) {
            workspace.compaction(host)
                .onSuccess { policy = it; failure = null }
                .onFailure { failure = it.message }
        }
        Column(Modifier.fillMaxWidth().testTag("compaction-settings")) {
            SectionLabel("대화 압축")
            failure?.let { message ->
                NoticeBox(
                    "압축 설정을 확인해 주세요",
                    message,
                    Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                    tone = NoticeTone.WARN,
                )
                SettingsRow("다시 확인", onClick = { attempt += 1 })
            }
            val current = policy
            if (current == null) {
                if (failure == null) {
                    SettingsRow("자동 압축", subtitle = "확인 중")
                } else if (!reachable) {
                    SettingsRow("자동 압축")
                }
            } else {
                val open = { target: CompactionEditor -> if (blocked == null && !saving) ({ editor = target }) else null }
                SettingsRow(
                    "자동 압축",
                    Modifier.testTag("compaction-auto"),
                    subtitle = (current.autoPercent?.let { "$it%가 차면 이전 내용을 요약해요." } ?: "모델에 맡겨요.") + " 봇 대화에는 적용되지 않아요.",
                    onClick = open(CompactionEditor.AUTO),
                )
                current.idle?.let { idle ->
                    SettingsRow(
                        "쉬는 대화 미리 압축",
                        subtitle = "1시간 넘게 쉰 긴 대화에 다시 말하면 전체 대신 요약과 최근 대화만 보내요. AI가 읽어 둔 파일은 다시 읽어야 할 수 있어요. 지금은 1시간 캐시를 쓴 Claude 대화에만 적용돼요.",
                        trailing = {
                            DsSwitch(
                                checked = idle.enabled,
                                onCheckedChange = { enabled ->
                                    saving = true
                                    scope.launch {
                                        try {
                                            workspace.changeCompaction(host, CompactionChange.IdleEnabled(enabled))
                                                .onSuccess { policy = it; failure = null }
                                                .onFailure { failure = it.message }
                                        } finally {
                                            saving = false
                                        }
                                    }
                                },
                                modifier = Modifier.testTag("compaction-idle-switch")
                                    .semantics { contentDescription = "쉬는 대화 미리 압축" },
                                enabled = blocked == null && !saving,
                            )
                        },
                    )
                    if (idle.enabled) {
                        SettingsRow(
                            "압축할 대화",
                            Modifier.testTag("compaction-idle-percent"),
                            subtitle = "${idle.minUsedPercent}% 이상. 이보다 적게 찬 대화는 그대로 둬요.",
                            onClick = open(CompactionEditor.IDLE),
                        )
                    }
                }
            }
            if (current != null || !reachable) {
                blocked?.let { SettingsRow(if (owner) "연결 확인 필요" else "보기 전용", subtitle = it) }
            }
        }
        val current = policy
        val close = { editor = null }
        val save: suspend (CompactionChange) -> Result<String> = { change ->
            workspace.changeCompaction(host, change).map { saved ->
                policy = saved
                failure = null
                "saved"
            }
        }
        when (editor) {
            CompactionEditor.AUTO -> PercentSheet(
                title = "자동 압축",
                detail = "대화가 이만큼 차면 이전 내용을 요약해서 자리를 비워요.",
                initial = current?.autoPercent,
                presets = AUTO_PRESETS,
                range = CompactionPolicy.PERCENT_RANGE,
                emptyLabel = "모델에 맡기기",
                blocked = blocked,
                close = close,
                save = { save(CompactionChange.Auto(it)) },
            )
            CompactionEditor.IDLE -> PercentSheet(
                title = "압축할 대화",
                detail = "이보다 적게 찬 대화는 그대로 둬요.",
                initial = current?.idle?.minUsedPercent,
                presets = IDLE_PRESETS,
                range = IdleCompaction.PERCENT_RANGE,
                emptyLabel = null,
                blocked = blocked,
                close = close,
                save = { percent -> save(CompactionChange.IdlePercent(requireNotNull(percent))) },
            )
            null -> Unit
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PercentSheet(
    title: String,
    detail: String,
    initial: Int?,
    presets: List<Int>,
    range: IntRange,
    emptyLabel: String?,
    blocked: String?,
    close: () -> Unit,
    save: suspend (Int?) -> Result<String>,
) {
    var selected by rememberSaveable { mutableStateOf(initial) }
    var typed by rememberSaveable { mutableStateOf(initial?.takeIf { it !in presets }?.toString().orEmpty()) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val typedValue = typed.toIntOrNull()?.takeIf { it in range }
    val valid = if (typed.isEmpty()) selected != null || emptyLabel != null else typedValue != null
    val working by rememberUpdatedState(busy)
    val sheetState = rememberModalBottomSheetState(
        skipPartiallyExpanded = true,
        confirmValueChange = { it != SheetValue.Hidden || !working },
    )
    val dismiss = { if (!busy) close() }
    AgentFlowModalBottomSheet(onDismissRequest = dismiss, sheetState = sheetState) {
        Column(
            Modifier
                .fillMaxWidth()
                .imePadding()
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        ) {
            SheetHeaderBar(title = title, onClose = dismiss)
            blocked?.let { Text(it, Modifier.semantics { liveRegion = LiveRegionMode.Polite }) }
            Text(detail)
            val pick = { value: Int? -> if (busy) null else ({ selected = value; typed = "" }) }
            emptyLabel?.let { label ->
                SettingsRow(label, subtitle = if (typed.isEmpty() && selected == null) "선택됨" else null, onClick = pick(null))
            }
            presets.forEach { preset ->
                SettingsRow("$preset%", subtitle = if (typed.isEmpty() && selected == preset) "선택됨" else null, onClick = pick(preset))
            }
            OutlinedTextField(
                typed,
                { typed = it },
                Modifier.fillMaxWidth().testTag("compaction-percent-input"),
                singleLine = true,
                enabled = !busy,
                label = { Text("직접 입력 (${range.first}–${range.last}%)") },
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                isError = typed.isNotEmpty() && typedValue == null,
            )
            error?.let { Text(it) }
            PrimaryActionButton(
                label = if (busy) "저장 중" else "저장",
                onClick = {
                    if (!busy) {
                        busy = true
                        scope.launch {
                            try {
                                save(if (typed.isEmpty()) selected else typedValue)
                                    .onSuccess { close() }
                                    .onFailure { error = it.message }
                            } finally {
                                busy = false
                            }
                        }
                    }
                },
                modifier = Modifier.fillMaxWidth(),
                enabled = valid && !busy && blocked == null,
            )
            SecondaryActionButton("취소", close, Modifier.fillMaxWidth(), enabled = !busy)
        }
    }
}
