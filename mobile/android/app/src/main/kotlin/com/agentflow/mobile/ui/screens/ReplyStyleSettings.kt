package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.AlertDialog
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
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.domain.repository.ReplyStyleResult
import com.agentflow.mobile.domain.repository.ReplyStyleSession
import com.agentflow.mobile.viewmodel.ReplyStyleViewModel
import kotlinx.coroutines.Job
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch

private const val OPEN_FAILED = "예문 설정을 확인하지 못했어요."

@Composable
internal fun ReplyStyleSettings(host: HostProfile, model: ReplyStyleViewModel = hiltViewModel()) {
    key(host, model) {
        val scope = rememberCoroutineScope()
        var session by remember { mutableStateOf<ReplyStyleSession?>(null) }
        var draft by remember { mutableStateOf("") }
        var busy by remember { mutableStateOf(false) }
        var confirming by remember { mutableStateOf(false) }
        var failure by remember { mutableStateOf<String?>(null) }
        var pending by remember { mutableStateOf<Job?>(null) }
        var stopped by remember { mutableStateOf(false) }
        var resolveQueued by remember { mutableStateOf(false) }
        fun resetExamples() {
            pending?.cancel()
            pending = null
            resolveQueued = false
            session = null
            failure = null
            draft = ""
            busy = false
            confirming = false
        }
        val editor = remember { PersonalDraftEditor(scope, ::resetExamples) }
        fun reset() {
            resetExamples()
            editor.revoke()
        }
        DisposableEffect(model) {
            val unsubscribe = model.onInvalidation { scope.launch { reset() } }
            onDispose { unsubscribe() }
        }
        fun perform(
            message: String,
            mutation: Boolean = true,
            notice: String? = null,
            action: suspend () -> ReplyStyleResult,
        ) {
            if (busy) return
            busy = true
            if (mutation) editor.beginExamplesChange()
            pending = scope.launch {
                val result = action()
                kotlinx.coroutines.currentCoroutineContext().ensureActive()
                if (mutation) editor.endExamplesChange()
                failure = notice.takeIf { result is ReplyStyleResult.Ready }
                val rejected = result == ReplyStyleResult.Rejected && session != null
                if (rejected) {
                    failure = "예문을 저장하지 못했어요. 입력 내용을 확인하세요."
                } else {
                    if (mutation) editor.examplesChanged()
                    if (result !is ReplyStyleResult.Ready) session = null
                    if (mutation || result !is ReplyStyleResult.Ready) draft = ""
                    when (result) {
                        is ReplyStyleResult.Ready -> if (!resolveQueued) {
                            session = result.session
                            editor.bind(result.session)
                            editor.reloaded(result.session)
                        }
                        ReplyStyleResult.Retry -> {
                            failure = message
                            editor.hide()
                        }
                        else -> editor.clear()
                    }
                }
                busy = false
                if (resolveQueued && !stopped) {
                    resolveQueued = false
                    val kept = failure.takeIf { rejected || result is ReplyStyleResult.Ready }
                    perform(failure ?: OPEN_FAILED, mutation = false, notice = kept) { model.open(host) }
                }
            }
        }
        fun refresh() = perform(failure ?: OPEN_FAILED, mutation = false) { model.open(host) }
        fun resolveAccess() {
            if (stopped) return
            val current = session
            if (busy) {
                resolveQueued = true
                if (current != null && editor.state != null) editor.recheck(current)
            } else if (!resolveQueued && current != null && editor.state != null) {
                editor.recheck(current)
            } else {
                resolveQueued = false
                refresh()
            }
        }
        LaunchedEffect(model) { refresh() }
        LaunchedEffect(model) {
            model.events().collect { event ->
                when (event) {
                    is DeskRealtimeEvent.PersonalAccessRevoked -> reset()
                    is DeskRealtimeEvent.PersonalStyleChanged -> {
                        editor.examplesChanged()
                        refresh()
                    }
                    is DeskRealtimeEvent.Reconnected -> resolveAccess()
                    else -> Unit
                }
            }
        }
        val lifecycle = LocalLifecycleOwner.current.lifecycle
        DisposableEffect(lifecycle) {
            val observer = LifecycleEventObserver { _, event ->
                if (event == Lifecycle.Event.ON_STOP) {
                    stopped = true
                    editor.enterBackground()
                } else if (event == Lifecycle.Event.ON_START) {
                    editor.enterForeground()
                    if (stopped) {
                        stopped = false
                        resolveAccess()
                    }
                }
            }
            lifecycle.addObserver(observer)
            onDispose { lifecycle.removeObserver(observer) }
        }
        val settings = session
        val unavailable = pending != null && !busy && settings == null && failure == null
        Column(if (unavailable) Modifier.testTag("reply-style-unavailable") else Modifier) {
            if (settings == null) {
                failure?.let { message ->
                    Text(message)
                    TextButton({ refresh() }, enabled = !busy) { Text("다시 확인") }
                }
            } else {
                DsCard {
                    SectionLabel("개인 답장 예문")
                    Text("저장한 예문 ${settings.count}개 · 허용한 내 기기에서 함께 사용해요.")
                    OutlinedTextField(
                        value = draft,
                        onValueChange = { draft = it; failure = null },
                        label = { Text("민감한 정보를 빼고 답장 예문을 입력하세요") },
                        enabled = !busy,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    failure?.let { Text(it) }
                    PrimaryActionButton(
                        "예문 저장",
                        { if (session === settings) perform("예문 저장 결과를 확인하지 못했어요.") { settings.save(draft) } },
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
                            TextButton({
                                confirming = false
                                if (session === settings) perform("예문 철회 결과를 확인하지 못했어요.") { settings.revoke() }
                            }) { Text("모두 삭제하고 철회") }
                        },
                        dismissButton = { TextButton({ confirming = false }) { Text("취소") } },
                    )
                }
            }
            PersonalDraftSection(editor, settings)
        }
    }
}
