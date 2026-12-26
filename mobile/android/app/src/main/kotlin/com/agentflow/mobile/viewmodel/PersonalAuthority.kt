package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.domain.repository.PersonalDraftOutcome
import com.agentflow.mobile.domain.repository.PersonalDraftRequest
import com.agentflow.mobile.domain.repository.PersonalDraftSource
import com.agentflow.mobile.domain.repository.PersonalDraftState
import com.agentflow.mobile.domain.repository.PersonalDraftVersion
import com.agentflow.mobile.domain.repository.ReplyStyleResult
import com.agentflow.mobile.domain.repository.ReplyStyleSession
import java.io.IOException
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

private const val OPEN_FAILED = "예문 설정을 확인하지 못했어요."
private const val CHECK_FAILED = "접근 권한을 확인하지 못해 초안을 숨겼어요."
private const val SAVE_REJECTED = "예문을 저장하지 못했어요. 입력 내용을 확인하세요."
private const val SAVE_UNCONFIRMED = "예문 저장 결과를 확인하지 못했어요."
private const val REVOKE_UNCONFIRMED = "예문 철회 결과를 확인하지 못했어요."
private const val WRITE_WITHHELD = "접근 권한을 다시 확인하느라 요청을 보내지 않았어요. 다시 시도해 주세요."
private const val REQUEST_REJECTED= "이 내용으로 초안을 만들 수 없어요. 민감한 내용과 글자 수를 확인해 주세요."
private const val REQUEST_FAILED = "초안을 만들지 못했어요. 다시 시도해 주세요."
private const val REQUEST_UNCONFIRMED = "초안 결과를 확인하지 못했어요. 초안 만들기를 누르면 같은 요청을 다시 확인해요."

internal class PersonalGrant(val session: ReplyStyleSession, val tenure: Long, val serial: Long)

internal interface PersonalApply

@Stable
internal class PersonalAuthority(
    private val scope: CoroutineScope,
    private val open: suspend () -> ReplyStyleResult,
) {
    private enum class Work { LOAD, WRITE, CREATE, APPLY }

    private class Operation(val work: Work, val generation: Long) : PersonalApply {
        var job: Job? = null
        var fenced = false
    }

    private val lock = Any()
    private var generation = 0L
    private var tenure = 0L
    private var serial = 0L
    private var draftFloor = 0L
    private var exampleFloor = 0L
    private var owner: Any? = null
    private var foreground = true
    private var disconnected by mutableStateOf(false)
    private var request = newRequest()
    private var typing: IntRange? = null
    private var started by mutableStateOf(false)
    private var running by mutableStateOf<Operation?>(null)
    private var refreshWanted by mutableStateOf(false)

    var grant by mutableStateOf<PersonalGrant?>(null)
        private set
    var loadFailure by mutableStateOf<String?>(null)
        private set
    var exampleText by mutableStateOf("")
        private set
    var exampleNotice by mutableStateOf<String?>(null)
        private set
    var opened by mutableStateOf(false)
        private set
    var input by mutableStateOf("")
        private set
    var requestNotice by mutableStateOf<String?>(null)
        private set
    var state by mutableStateOf<PersonalDraftState?>(null)
        private set

    val idle: Boolean get() = running == null && !refreshWanted
    val writable: Boolean get() = !refreshWanted && (running == null || running?.work == Work.APPLY)
    val typable: Boolean get() = running?.work != Work.WRITE
    val creating: Boolean get() = running?.work == Work.CREATE
    val pendingApply: PersonalApply? get() = running?.takeIf { it.work == Work.APPLY }
    val unavailable: Boolean get() = started && (disconnected || idle) && grant == null && loadFailure == null

    private fun newRequest() = PersonalDraftRequest { UUID.randomUUID().toString() }

    private fun issue(session: ReplyStyleSession) {
        serial += 1
        grant = PersonalGrant(session, tenure, serial)
    }

    private fun accepts(at: PersonalGrant, floor: Long) = at.tenure == tenure && at.serial >= floor

    private fun cover() {
        generation += 1
        grant = null
    }

    private fun clearDraft() {
        request = newRequest()
        typing = null
        draftFloor = serial + 1
        opened = false
        input = ""
        requestNotice = null
        state = null
    }

    private fun purge() {
        cover()
        tenure += 1
        owner = null
        clearDraft()
        exampleText = ""
        exampleNotice = null
        loadFailure = null
    }

    private fun preempt() {
        val stopped = running
        running = null
        stopped?.job?.cancel()
    }

    private fun launchWork(work: Work, block: suspend (Operation) -> Unit) {
        val operation = Operation(work, generation)
        running = operation
        operation.job = scope.launch { block(operation) }
    }

    private suspend fun <T> attempt(fallback: T, action: suspend () -> T): T = try {
        action()
    } catch (_: CancellationException) {
        fallback
    } catch (_: IOException) {
        fallback
    }

    private fun settle(operation: Operation, transition: () -> Unit) = synchronized(lock) {
        if (running === operation) {
            running = null
            transition()
            pump()
        }
    }

    private fun permits(operation: Operation): Boolean = synchronized(lock) {
        val current = running === operation && isLatest(operation)
        if (!current) operation.fenced = true
        current
    }

    private fun pump() {
        if (!foreground || disconnected || !refreshWanted || running != null) return
        refreshWanted = false
        launchWork(Work.LOAD, ::load)
    }

    private fun requestRefresh() {
        refreshWanted = true
        pump()
    }

    private fun isLatest(operation: Operation) = operation.generation == generation && !refreshWanted

    private suspend fun load(operation: Operation) {
        val result = attempt(ReplyStyleResult.Retry) { open() }
        val session = (result as? ReplyStyleResult.Ready)?.session
        val proceed = session != null && synchronized(lock) { running === operation && isLatest(operation) }
        val check = if (session != null && proceed) {
            attempt(PersonalDraftOutcome.Unconfirmed) { session.checkExamples() }
        } else {
            null
        }
        settle(operation) {
            when {
                result == ReplyStyleResult.Denied || check == PersonalDraftOutcome.Denied -> purge()
                !isLatest(operation) -> Unit
                session == null || check == null -> loadFailed(OPEN_FAILED)
                else -> checked(session, check)
            }
        }
    }

    private fun loadFailed(message: String) {
        cover()
        exampleNotice = null
        loadFailure = loadFailure ?: message
    }

    private fun checked(session: ReplyStyleSession, check: PersonalDraftOutcome<List<String>>) {
        if (owner != null && owner != session.access) purge()
        owner = session.access
        state = state?.let { it.rechecked(it.version, check) }
        if (check is PersonalDraftOutcome.Success) {
            loadFailure = null
            issue(session)
        } else {
            loadFailed(if (opened) CHECK_FAILED else OPEN_FAILED)
        }
    }

    private fun dropStyle() {
        if (running?.work == Work.APPLY) preempt()
        state = state?.examplesChanged()
    }

    private fun canStart(at: PersonalGrant) = foreground && idle && at === grant

    fun start() = synchronized(lock) {
        if (!started) {
            started = true
            requestRefresh()
        }
    }

    fun retry() = synchronized(lock) {
        if (idle && !disconnected && grant == null) requestRefresh()
    }

    fun receive(event: DeskRealtimeEvent) {
        when (event) {
            is DeskRealtimeEvent.PersonalAccessRevoked -> invalidate()
            is DeskRealtimeEvent.PersonalCapabilityChanged -> capabilityChanged()
            is DeskRealtimeEvent.Disconnected -> disconnect()
            is DeskRealtimeEvent.PersonalStyleChanged -> synchronized(lock) {
                dropStyle()
                requestRefresh()
            }
            is DeskRealtimeEvent.Reconnected -> synchronized(lock) {
                if (event.sameConnection && !disconnected) {
                    generation += 1
                } else {
                    disconnected = false
                    cover()
                }
                requestRefresh()
            }
            else -> Unit
        }
    }

    fun capabilityChanged() = synchronized(lock) {
        preempt()
        purge()
        requestRefresh()
    }

    fun disconnect() = synchronized(lock) {
        disconnected = true
        refreshWanted = false
        preempt()
        purge()
    }

    fun invalidate() = synchronized(lock) {
        if (running?.work == Work.LOAD) refreshWanted = true
        preempt()
        purge()
        pump()
    }

    fun enterBackground() = synchronized(lock) {
        if (foreground) {
            foreground = false
            when (running?.work) {
                Work.CREATE -> {
                    preempt()
                    requestNotice = REQUEST_UNCONFIRMED
                }
                Work.APPLY -> {
                    preempt()
                    state = state?.cancel()
                }
                else -> Unit
            }
            cover()
        }
    }

    fun enterForeground() = synchronized(lock) {
        if (!foreground) {
            foreground = true
            cover()
            requestRefresh()
        }
    }

    fun typeExample(at: PersonalGrant, text: String) = synchronized(lock) {
        if (accepts(at, exampleFloor) && typable) {
            exampleFloor = at.serial
            exampleText = text
            exampleNotice = null
        }
    }

    fun save(at: PersonalGrant) = synchronized(lock) {
        val text = exampleText
        if (at.session.canSave(text)) write(at, SAVE_UNCONFIRMED) { isCurrent -> at.session.save(text, isCurrent) }
    }

    fun revokeExamples(at: PersonalGrant) = synchronized(lock) {
        write(at, REVOKE_UNCONFIRMED) { isCurrent -> at.session.revoke(isCurrent) }
    }

    private fun write(
        at: PersonalGrant,
        unconfirmed: String,
        action: suspend (isCurrent: () -> Boolean) -> ReplyStyleResult,
    ) {
        if (!foreground || !writable || at !== grant) return
        if (running != null) dropStyle()
        exampleFloor = at.serial
        exampleNotice = null
        launchWork(Work.WRITE) { operation ->
            val result = attempt(ReplyStyleResult.Retry) { action { permits(operation) } }
            settle(operation) { wrote(operation, at, result, unconfirmed) }
        }
    }

    private fun wrote(operation: Operation, at: PersonalGrant, result: ReplyStyleResult, unconfirmed: String) {
        if (operation.fenced && result != ReplyStyleResult.Denied) {
            exampleNotice = WRITE_WITHHELD
            return
        }
        if (result != ReplyStyleResult.Rejected) exampleFloor = serial + 1
        when (result) {
            is ReplyStyleResult.Ready -> if (result.session.access != at.session.access) {
                purge()
                refreshWanted = true
            } else {
                dropStyle()
                exampleText = ""
                if (operation.generation == generation) issue(result.session)
            }
            ReplyStyleResult.Rejected -> exampleNotice = SAVE_REJECTED
            ReplyStyleResult.Retry -> {
                dropStyle()
                cover()
                loadFailure = unconfirmed
            }
            ReplyStyleResult.Denied -> purge()
        }
    }

    fun reopen(at: PersonalGrant, open: Boolean) = synchronized(lock) {
        if (at === grant) {
            if (running?.work == Work.CREATE || running?.work == Work.APPLY) preempt()
            clearDraft()
            issue(at.session)
            opened = open
            pump()
        }
    }

    fun type(at: PersonalGrant, text: String) = synchronized(lock) {
        if (accepts(at, draftFloor) && opened && !creating && state == null) {
            draftFloor = at.serial
            input = text
            requestNotice = null
        }
    }

    fun create(at: PersonalGrant) = synchronized(lock) {
        val text = input
        if (canStart(at) && opened && state == null && at.session.canRequestDraft(text)) {
            draftFloor = at.serial
            val key = request.keyFor(text)
            requestNotice = null
            launchWork(Work.CREATE) { operation ->
                val outcome = attempt(PersonalDraftOutcome.Unconfirmed) {
                    at.session.createDraft(key, text) { permits(operation) }
                }
                settle(operation) {
                    if (operation.fenced && outcome != PersonalDraftOutcome.Denied) {
                        requestNotice = WRITE_WITHHELD
                    } else {
                        created(at, outcome)
                    }
                }
            }
        }
    }

    private fun created(at: PersonalGrant, outcome: PersonalDraftOutcome<PersonalDraftSource>) {
        when (outcome) {
            is PersonalDraftOutcome.Success -> if (outcome.value.access != at.session.access) {
                purge()
            } else {
                request = newRequest()
                typing = null
                input = ""
                state = PersonalDraftState(outcome.value)
            }
            PersonalDraftOutcome.Denied -> purge()
            else -> requestNotice = when {
                !request.settled(outcome) -> REQUEST_UNCONFIRMED
                outcome == PersonalDraftOutcome.Rejected -> REQUEST_REJECTED
                else -> REQUEST_FAILED
            }
        }
    }

    fun edit(at: PersonalGrant, version: PersonalDraftVersion, text: String) = synchronized(lock) {
        val current = state?.takeIf { it.version.source === version.source && accepts(at, draftFloor) }
        if (current != null) {
            val revision = current.version.revision
            val accepted = typing?.takeIf { it.last == revision } ?: revision..revision
            if (version.revision in accepted) {
                val edited = current.edit(current.version, text)
                draftFloor = at.serial
                typing = version.revision..edited.version.revision
                if (edited !== current && running?.work == Work.APPLY) preempt()
                state = edited
                pump()
            }
        }
    }

    fun apply(at: PersonalGrant, version: PersonalDraftVersion) = synchronized(lock) {
        val current = state
        if (current != null && canStart(at) && version.source.access == at.session.access) {
            val pending = current.start(version)
            if (pending !== current) {
                draftFloor = at.serial
                state = pending
                launchWork(Work.APPLY) { operation ->
                    val outcome = attempt(PersonalDraftOutcome.Unconfirmed) {
                        at.session.applyStyle(version.source) { permits(operation) }
                    }
                    settle(operation) {
                        when {
                            outcome == PersonalDraftOutcome.Denied -> purge()
                            operation.fenced -> state = state?.cancel()
                            else -> state = state?.finish(version, outcome)
                        }
                    }
                }
            }
        }
    }

    fun cancelApply(at: PersonalApply) = synchronized(lock) {
        if (pendingApply === at) {
            preempt()
            state = state?.cancel()
            pump()
        }
    }

    fun undo(at: PersonalGrant, version: PersonalDraftVersion) = synchronized(lock) {
        if (at === grant) {
            draftFloor = at.serial
            state = state?.undo(version)
        }
    }
}
