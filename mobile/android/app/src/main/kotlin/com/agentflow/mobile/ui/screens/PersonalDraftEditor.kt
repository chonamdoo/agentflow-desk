package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.domain.repository.PersonalDraftNotice
import com.agentflow.mobile.domain.repository.PersonalDraftOutcome
import com.agentflow.mobile.domain.repository.PersonalDraftPhase
import com.agentflow.mobile.domain.repository.PersonalDraftRequest
import com.agentflow.mobile.domain.repository.PersonalDraftState
import com.agentflow.mobile.domain.repository.PersonalDraftVersion
import com.agentflow.mobile.domain.repository.ReplyStyleSession
import java.util.UUID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch

private const val REQUEST_REJECTED = "이 내용으로 초안을 만들 수 없어요. 민감한 내용과 글자 수를 확인해 주세요."
private const val REQUEST_FAILED = "초안을 만들지 못했어요. 다시 시도해 주세요."
private const val REQUEST_UNCONFIRMED = "초안 결과를 확인하지 못했어요. 초안 만들기를 누르면 같은 요청을 다시 확인해요."

@Stable
internal class PersonalDraftEditor(
    private val scope: CoroutineScope,
    private val onDenied: () -> Unit,
) {
    var opened by mutableStateOf(false)
        private set
    var input by mutableStateOf("")
        private set
    var creating by mutableStateOf(false)
        private set
    var requestNotice by mutableStateOf<String?>(null)
        private set
    var state by mutableStateOf<PersonalDraftState?>(null)
        private set
    var confirmed by mutableStateOf(true)
        private set
    var recheckFailed by mutableStateOf(false)
        private set
    var examplesChanging by mutableStateOf(false)
        private set
    private var request = newRequest()
    private var job: Job? = null
    private var owner: Any? = null
    private var foreground = true
    private var typing: IntRange? = null

    private fun newRequest() = PersonalDraftRequest { UUID.randomUUID().toString() }

    private fun stop() {
        job?.cancel()
        job = null
    }

    private fun launchRequest(block: suspend () -> Unit) {
        stop()
        job = scope.launch { block() }
    }

    private fun owns(session: ReplyStyleSession): Boolean {
        if (owner == null) owner = session.access
        return owner == session.access
    }

    private fun deny() {
        revoke()
        onDenied()
    }

    fun bind(session: ReplyStyleSession) {
        if (owner == session.access) return
        clear()
        owner = session.access
    }

    fun revoke() {
        examplesChanging = false
        clear()
    }

    fun reopen(open: Boolean) {
        stop()
        typing = null
        recheckFailed = false
        request = newRequest()
        opened = open
        input = ""
        creating = false
        requestNotice = null
        state = null
        confirmed = true
    }

    fun clear() = reopen(false)

    fun type(text: String) {
        if (!opened || creating || state != null) return
        input = text
        requestNotice = null
    }

    fun create(session: ReplyStyleSession) {
        if (!opened || !confirmed || creating || state != null) return
        if (!owns(session) || !session.canRequestDraft(input)) return
        val text = input
        val key = request.keyFor(text)
        creating = true
        requestNotice = null
        launchRequest {
            val outcome = session.createDraft(key, text)
            currentCoroutineContext().ensureActive()
            creating = false
            when (outcome) {
                is PersonalDraftOutcome.Success -> if (outcome.value.access != session.access) {
                    deny()
                } else {
                    request = newRequest()
                    input = ""
                    state = PersonalDraftState(outcome.value)
                }
                PersonalDraftOutcome.Denied -> deny()
                else -> requestNotice = when {
                    !request.settled(outcome) -> REQUEST_UNCONFIRMED
                    outcome == PersonalDraftOutcome.Rejected -> REQUEST_REJECTED
                    else -> REQUEST_FAILED
                }
            }
        }
    }

    fun edit(at: PersonalDraftVersion, text: String) {
        val current = state?.takeIf { it.version.source === at.source } ?: return
        val revision = current.version.revision
        val accepted = typing?.takeIf { it.last == revision } ?: revision..revision
        if (at.revision !in accepted) return
        val edited = current.edit(current.version, text)
        typing = at.revision..edited.version.revision
        if (edited === current) return
        if (current.phase == PersonalDraftPhase.PENDING) stop()
        state = edited
    }

    fun apply(session: ReplyStyleSession, at: PersonalDraftVersion) {
        val current = state ?: return
        if (!confirmed || examplesChanging || !owns(session) || at.source.access != session.access) return
        val started = current.start(at)
        if (started === current) return
        state = started
        launchRequest {
            val outcome = session.applyStyle(at.source) { state === started }
            currentCoroutineContext().ensureActive()
            if (outcome == PersonalDraftOutcome.Denied) {
                deny()
            } else {
                state = state?.finish(at, outcome)
            }
        }
    }

    fun undo(at: PersonalDraftVersion) {
        state = state?.undo(at)
    }

    fun cancelApply() {
        if (state?.phase != PersonalDraftPhase.PENDING) return
        stop()
        state = state?.cancel()
    }

    fun beginExamplesChange() {
        examplesChanging = true
        if (state?.phase == PersonalDraftPhase.PENDING) examplesChanged()
    }

    fun endExamplesChange() {
        examplesChanging = false
    }

    fun examplesChanged() {
        if (state?.phase == PersonalDraftPhase.PENDING) stop()
        state = state?.examplesChanged()
    }

    fun enterBackground() {
        foreground = false
        hide()
    }

    fun enterForeground() {
        foreground = true
    }

    fun hide() {
        stop()
        recheckFailed = false
        if (creating) {
            creating = false
            requestNotice = REQUEST_UNCONFIRMED
        }
        state = state?.cancel()
        if (opened) confirmed = false
    }

    fun reloaded(session: ReplyStyleSession) {
        if (confirmed || !foreground || !owns(session)) return
        if (state != null) {
            recheck(session)
        } else {
            stop()
            recheckFailed = false
            confirmed = true
        }
    }

    fun recheck(session: ReplyStyleSession) {
        val current = state
        if (!foreground || !opened || creating || current?.phase == PersonalDraftPhase.PENDING || !owns(session)) return
        recheckFailed = false
        launchRequest {
            val outcome = session.checkExamples()
            currentCoroutineContext().ensureActive()
            if (outcome == PersonalDraftOutcome.Denied) {
                deny()
            } else {
                if (current != null) state = state?.rechecked(current.version, outcome)
                if (outcome is PersonalDraftOutcome.Success) confirmed = true else recheckFailed = true
            }
        }
    }
}

private fun PersonalDraftNotice.text(): String = when (this) {
    PersonalDraftNotice.NO_EXAMPLES -> "저장한 예문이 없어요. 예문을 저장한 뒤 적용해 주세요."
    PersonalDraftNotice.EXAMPLES_CHANGED -> "예문이 바뀌어 적용하지 않았어요. 초안을 유지해요."
    PersonalDraftNotice.UNCONFIRMED -> "적용 결과를 확인하지 못했어요. 다시 적용해 주세요."
    PersonalDraftNotice.EXPIRED -> "이 초안에는 더 이상 말투를 적용할 수 없어요."
    PersonalDraftNotice.UNVERIFIED -> "내용이 그대로인지 확인하지 못해 적용하지 않았어요. 원래 초안을 유지해요."
    PersonalDraftNotice.CANCELLED -> "적용을 취소했어요. 원래 초안을 유지해요."
    PersonalDraftNotice.FAILED, PersonalDraftNotice.RECHECK_FAILED -> "말투를 적용하지 못했어요. 원래 초안을 유지해요."
}

@Composable
private fun DraftStatus(text: String) {
    Text(text, Modifier.semantics { liveRegion = LiveRegionMode.Polite })
}

@Composable
internal fun PersonalDraftSection(editor: PersonalDraftEditor, session: ReplyStyleSession?) {
    if (!editor.confirmed) {
        if (editor.recheckFailed && session != null) {
            DsCard {
                SectionLabel("개인 답장 초안")
                DraftStatus("접근 권한을 확인하지 못해 초안을 숨겼어요.")
                SecondaryActionButton("초안 다시 확인", { editor.recheck(session) })
            }
        }
        return
    }
    if (session == null && !editor.opened) return
    val draft = editor.state
    DsCard {
        SectionLabel(if (draft == null) "개인 답장 작성" else "개인 답장 초안")
        when {
            draft != null -> DraftFields(editor, session, draft)
            !editor.opened -> {
                Text("초안을 만들어도 답장은 발송하지 않아요.")
                SecondaryActionButton("답장 초안 작성", { editor.reopen(true) })
            }
            else -> {
                Text("초안 만들기를 누르면 여기에 입력한 내용만 AI 모델에 보내요. 1000자까지 쓸 수 있어요. 답장은 발송하지 않아요.")
                OutlinedTextField(
                    value = editor.input,
                    onValueChange = editor::type,
                    label = { Text("답장에 담을 내용을 입력하세요") },
                    enabled = !editor.creating,
                    modifier = Modifier.fillMaxWidth(),
                )
                PrimaryActionButton(
                    "초안 만들기",
                    { session?.let(editor::create) },
                    enabled = !editor.creating && session?.canRequestDraft(editor.input) == true,
                )
                SecondaryActionButton("작성 닫기", editor::clear)
                if (editor.creating) DraftStatus("초안을 만들고 있어요.")
                editor.requestNotice?.let { DraftStatus(it) }
            }
        }
    }
}

@Composable
private fun DraftFields(editor: PersonalDraftEditor, session: ReplyStyleSession?, draft: PersonalDraftState) {
    Text("이번만 적용을 누르면 저장한 예문과 이 초안을 AI 모델에 보내요. 답장은 발송하지 않아요. 초안을 직접 고치면 말투를 적용할 수 없어요.")
    OutlinedTextField(
        value = draft.body,
        onValueChange = { editor.edit(draft.version, it) },
        label = { Text("개인 답장 초안") },
        modifier = Modifier.fillMaxWidth(),
    )
    PrimaryActionButton(
        "이번만 적용",
        { session?.let { editor.apply(it, draft.version) } },
        enabled = session != null && !editor.examplesChanging && draft.phase == PersonalDraftPhase.READY,
    )
    when (draft.phase) {
        PersonalDraftPhase.PENDING -> {
            SecondaryActionButton("적용 취소", editor::cancelApply)
            DraftStatus("말투를 적용하고 있어요.")
        }
        PersonalDraftPhase.APPLIED -> {
            SecondaryActionButton("되돌리기", { editor.undo(draft.version) })
            DraftStatus("이 초안에 말투를 적용했어요.")
        }
        else -> draft.notice?.let { DraftStatus(it.text()) }
    }
    SecondaryActionButton("초안 버리고 새로 작성", { editor.reopen(true) })
}
