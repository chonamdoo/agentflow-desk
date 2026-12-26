package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraForm
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.viewmodel.PersonalAuthority
import com.agentflow.mobile.viewmodel.PersonalGrant
import com.agentflow.mobile.viewmodel.ReplyStyleViewModel

@Composable
internal fun ReplyStyleSettings(host: HostProfile, model: ReplyStyleViewModel = hiltViewModel()) {
    key(host, model) {
        val scope = rememberCoroutineScope()
        val authority = remember(host, model) { model.authority(host, scope) }
        DisposableEffect(authority) {
            val unsubscribe = model.onInvalidation { authority.invalidate() }
            onDispose { unsubscribe() }
        }
        LaunchedEffect(authority) { model.events().collect { authority.receive(it) } }
        LaunchedEffect(authority) { authority.start() }
        val lifecycle = LocalLifecycleOwner.current.lifecycle
        DisposableEffect(lifecycle, authority) {
            val observer = LifecycleEventObserver { _, event ->
                if (event == Lifecycle.Event.ON_STOP) {
                    authority.enterBackground()
                } else if (event == Lifecycle.Event.ON_START) {
                    authority.enterForeground()
                }
            }
            lifecycle.addObserver(observer)
            onDispose {
                lifecycle.removeObserver(observer)
                authority.enterBackground()
                authority.invalidate()
            }
        }
        val grant = authority.grant
        Column(if (authority.unavailable) Modifier.testTag("reply-style-unavailable") else Modifier) {
            if (grant == null) {
                authority.loadFailure?.let { message ->
                    Text(message, Modifier.semantics { liveRegion = LiveRegionMode.Polite })
                    TextButton(
                        onClick = { authority.retry() },
                        enabled = authority.idle,
                        modifier = Modifier.heightIn(min = AgentFlowComponentSize.controlMd),
                    ) { Text("다시 확인") }
                }
            } else {
                ExampleSettings(authority, grant)
                PersonalDraftSection(authority, grant)
            }
        }
    }
}

@Composable
private fun ExampleSettings(authority: PersonalAuthority, grant: PersonalGrant) {
    val sheetController = LocalNaraSheetController.current
    var confirming by remember(grant) { mutableStateOf(false) }
    val settings = grant.session
    DsCard {
        NaraForm(
            saveLabel = "예문 저장",
            saveEnabled = authority.writable && settings.canSave(authority.exampleText),
            onSave = { authority.save(grant) },
        ) {
            SectionLabel("개인 답장 예문")
            NaraRow(
                title = "저장한 예문 ${settings.count}개",
                subtitle = "허용한 내 기기에서 함께 사용해요.",
            )
            OutlinedTextField(
                value = authority.exampleText,
                onValueChange = { authority.typeExample(grant, it) },
                label = { Text("민감한 정보를 빼고 답장 예문을 입력하세요") },
                enabled = authority.writable,
                modifier = Modifier.fillMaxWidth(),
            )
            authority.exampleNotice?.let { Text(it, Modifier.semantics { liveRegion = LiveRegionMode.Polite }) }
        }
        if (settings.count > 0) {
            DangerActionButton(
                "모두 삭제하고 철회",
                {
                    val spec = NaraAlertSpec(
                        title = "연결된 내 모든 기기에서 예문을 삭제할까요?",
                        body = "삭제하면 이 예문은 모든 기기에서 제거됩니다.",
                        confirmLabel = "모두 삭제하고 철회",
                        cancelLabel = "취소",
                        destructive = true,
                        onConfirm = { authority.revokeExamples(grant) },
                    )
                    if (sheetController != null) {
                        sheetController.openAlert(spec)
                    } else {
                        confirming = true
                    }
                },
                enabled = authority.writable,
            )
        }
    }
    if (confirming) {
        val spec = NaraAlertSpec(
            title = "연결된 내 모든 기기에서 예문을 삭제할까요?",
            body = "삭제하면 이 예문은 모든 기기에서 제거됩니다.",
            confirmLabel = "모두 삭제하고 철회",
            cancelLabel = "취소",
            destructive = true,
            onConfirm = {
                confirming = false
                authority.revokeExamples(grant)
            },
            onDismiss = { confirming = false },
        )
        NaraAlert(
            spec = spec,
            onConfirm = spec.onConfirm,
            onDismiss = spec.onDismiss,
        )
    }
}
