package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.domain.repository.ReplyStyleSession
import com.agentflow.mobile.viewmodel.ReplyStyleViewModel
import kotlinx.coroutines.launch

@Composable
internal fun ReplyStyleSettings(host: HostProfile, model: ReplyStyleViewModel = hiltViewModel()) {
    key(host) {
        val scope = rememberCoroutineScope()
        var session by remember { mutableStateOf<ReplyStyleSession?>(null) }
        var draft by remember { mutableStateOf("") }
        var busy by remember { mutableStateOf(false) }
        var confirming by remember { mutableStateOf(false) }
        LaunchedEffect(model) { session = model.open(host) }
        val settings = session ?: return@key
        fun change(action: suspend () -> ReplyStyleSession?) {
            if (busy || session !== settings) return
            busy = true
            scope.launch {
                session = action()
                draft = ""
                busy = false
            }
        }
        DsCard {
            SectionLabel("개인 답장 예문")
            Text("저장한 예문 ${settings.count}개 · 허용한 내 기기에서 함께 사용해요.")
            OutlinedTextField(
                value = draft,
                onValueChange = { draft = it },
                label = { Text("민감한 정보를 빼고 답장 예문을 입력하세요") },
                enabled = !busy,
                modifier = Modifier.fillMaxWidth(),
            )
            PrimaryActionButton(
                "예문 저장",
                { change { settings.save(draft) } },
                enabled = !busy && settings.canSave(draft),
            )
            if (settings.count > 0) {
                DangerActionButton("모두 삭제하고 철회", { confirming = true }, enabled = !busy)
            }
        }
        if (confirming) {
            AlertDialog(
                onDismissRequest = { confirming = false },
                title = { Text("연결된 내 모든 기기에서 예문을 삭제할까요?") },
                confirmButton = {
                    TextButton({ confirming = false; change { settings.revoke() } }) { Text("모두 삭제하고 철회") }
                },
                dismissButton = { TextButton({ confirming = false }) { Text("취소") } },
            )
        }
    }
}
