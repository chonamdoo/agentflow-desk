package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.domain.repository.AnswerTone
import com.agentflow.mobile.domain.repository.AnswerTonePreset
import com.agentflow.mobile.viewmodel.WorkspaceViewModel

@Composable
internal fun AnswerToneSettings(host: HostProfile, workspace: WorkspaceViewModel, writable: Boolean) {
    key(host) {
        var tone by remember { mutableStateOf<AnswerTone?>(null) }
        var failure by remember { mutableStateOf<String?>(null) }
        var attempt by remember { mutableIntStateOf(0) }
        var editing by remember { mutableStateOf(false) }
        LaunchedEffect(attempt) {
            workspace.answerTone(host)
                .onSuccess { tone = it; failure = null }
                .onFailure { failure = it.message }
        }
        val current = tone
        if (current != null || failure != null) {
            Column(Modifier.fillMaxWidth().testTag("answer-tone-settings")) {
                SectionLabel("답변 말투")
                failure?.let { message ->
                    NoticeBox(
                        "말투를 확인해 주세요",
                        message,
                        Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                        tone = NoticeTone.WARN,
                    )
                    SettingsRow("다시 확인", onClick = { attempt += 1 })
                }
                if (current != null) {
                    SettingsRow(
                        current.preset.label,
                        Modifier.testTag("answer-tone"),
                        subtitle = "${current.preset.detail} 어떤 AI를 쓰든 똑같이 적용돼요.",
                        onClick = if (writable) ({ editing = true }) else null,
                    )
                    if (!writable) SettingsRow("보기 전용", subtitle = "이 기기는 보기만 할 수 있어요. 바꾸려면 승인·검토 권한으로 다시 연결해 주세요.")
                }
            }
        }
        if (editing && current != null) {
            AnswerToneDialog(current, close = { editing = false }) { chosen ->
                workspace.changeAnswerTone(host, chosen).map { saved ->
                    tone = saved
                    failure = null
                    "saved"
                }
            }
        }
    }
}

@Composable
private fun AnswerToneDialog(current: AnswerTone, close: () -> Unit, save: suspend (AnswerTone) -> Result<String>) {
    var preset by remember { mutableStateOf(current.preset) }
    var text by remember { mutableStateOf(current.customText) }
    val length = text.codePointCount(0, text.length)
    val tooLong = length > AnswerTone.MAX_CUSTOM_CHARS
    val valid = preset != AnswerTonePreset.CUSTOM || (text.isNotBlank() && !tooLong)
    PreferenceDialog("답변 말투", valid, close, { save(AnswerTone(preset, text.trim())) },
        preset != current.preset || text != current.customText) { busy ->
        Text("다음 답변부터 적용돼요.")
        AnswerTonePreset.entries.forEach { option ->
            SettingsRow(
                option.label,
                Modifier.testTag("answer-tone-${option.wire}"),
                subtitle = if (preset == option) "선택됨 · ${option.detail}" else option.detail,
                onClick = if (busy) null else ({ preset = option }),
            )
        }
        if (preset == AnswerTonePreset.CUSTOM) {
            OutlinedTextField(
                text,
                { text = it },
                Modifier.fillMaxWidth().testTag("answer-tone-text"),
                enabled = !busy,
                minLines = 3,
                maxLines = 8,
                label = { Text("원하는 말투") },
                placeholder = { Text("예: 초보자도 알기 쉽게 핵심부터 짧게 답해 주세요.") },
                supportingText = { Text("$length / ${AnswerTone.MAX_CUSTOM_CHARS}자") },
                isError = tooLong,
            )
        }
    }
}
