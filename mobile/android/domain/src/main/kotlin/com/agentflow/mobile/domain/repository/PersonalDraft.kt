package com.agentflow.mobile.domain.repository

class PersonalDraftSource(val requestId: String, val body: String, val access: Any)

data class StyledPersonalDraft(val body: String, val examples: List<String>)

sealed interface PersonalDraftOutcome<out T> {
    data class Success<T>(val value: T) : PersonalDraftOutcome<T>
    data object Denied : PersonalDraftOutcome<Nothing>
    data object Rejected : PersonalDraftOutcome<Nothing>
    data object InvalidReply : PersonalDraftOutcome<Nothing>
    data object Unconfirmed : PersonalDraftOutcome<Nothing>
    data class Refused(val code: String) : PersonalDraftOutcome<Nothing>
}

enum class PersonalDraftPhase { READY, PENDING, APPLIED, CLOSED }

enum class PersonalDraftNotice {
    NO_EXAMPLES, EXAMPLES_CHANGED, UNCONFIRMED, EXPIRED, UNVERIFIED, CANCELLED, FAILED, RECHECK_FAILED,
}

data class PersonalDraftVersion(val source: PersonalDraftSource, val revision: Int)

data class PersonalDraftState(
    val version: PersonalDraftVersion,
    val body: String,
    val phase: PersonalDraftPhase = PersonalDraftPhase.READY,
    val notice: PersonalDraftNotice? = null,
    val original: String? = null,
    val examples: List<String>? = null,
) {
    constructor(source: PersonalDraftSource) : this(PersonalDraftVersion(source, 0), source.body)

    private fun write(
        body: String,
        phase: PersonalDraftPhase,
        notice: PersonalDraftNotice? = null,
        original: String? = null,
        examples: List<String>? = null,
    ) = PersonalDraftState(version.copy(revision = version.revision + 1), body, phase, notice, original, examples)

    private fun restore(notice: PersonalDraftNotice?): PersonalDraftState {
        val text = original
        return if (phase == PersonalDraftPhase.APPLIED && text != null) write(text, PersonalDraftPhase.CLOSED, notice) else this
    }

    fun edit(at: PersonalDraftVersion, text: String): PersonalDraftState =
        if (at == version && text != body) write(text, PersonalDraftPhase.CLOSED) else this

    fun start(at: PersonalDraftVersion): PersonalDraftState =
        if (phase == PersonalDraftPhase.READY && at == version) copy(phase = PersonalDraftPhase.PENDING, notice = null) else this

    fun finish(at: PersonalDraftVersion, outcome: PersonalDraftOutcome<StyledPersonalDraft>): PersonalDraftState {
        if (phase != PersonalDraftPhase.PENDING || at != version) return this
        if (outcome is PersonalDraftOutcome.Success) {
            return write(outcome.value.body, PersonalDraftPhase.APPLIED, original = body, examples = outcome.value.examples)
        }
        val code = (outcome as? PersonalDraftOutcome.Refused)?.code
        val next = when {
            outcome == PersonalDraftOutcome.Unconfirmed || code == "style_pending" || code == "draft_pending" ->
                PersonalDraftNotice.UNCONFIRMED
            code == "style_unavailable" -> PersonalDraftNotice.NO_EXAMPLES
            code == "style_changed" -> PersonalDraftNotice.EXAMPLES_CHANGED
            code == "draft_expired" || code == "draft_not_found" -> PersonalDraftNotice.EXPIRED
            code == "style_facts_unverified" -> PersonalDraftNotice.UNVERIFIED
            else -> PersonalDraftNotice.FAILED
        }
        val retry = next == PersonalDraftNotice.UNCONFIRMED || next == PersonalDraftNotice.NO_EXAMPLES
        return copy(phase = if (retry) PersonalDraftPhase.READY else PersonalDraftPhase.CLOSED, notice = next)
    }

    fun undo(at: PersonalDraftVersion): PersonalDraftState = if (at == version) restore(null) else this

    fun cancel(): PersonalDraftState = if (phase == PersonalDraftPhase.PENDING) {
        copy(phase = PersonalDraftPhase.CLOSED, notice = PersonalDraftNotice.CANCELLED)
    } else {
        this
    }

    fun examplesChanged(): PersonalDraftState = if (phase == PersonalDraftPhase.PENDING) {
        copy(phase = PersonalDraftPhase.CLOSED, notice = PersonalDraftNotice.EXAMPLES_CHANGED)
    } else {
        restore(PersonalDraftNotice.EXAMPLES_CHANGED)
    }

    fun rechecked(at: PersonalDraftVersion, outcome: PersonalDraftOutcome<List<String>>): PersonalDraftState = when {
        at != version || phase != PersonalDraftPhase.APPLIED -> this
        outcome !is PersonalDraftOutcome.Success -> restore(PersonalDraftNotice.RECHECK_FAILED)
        outcome.value != examples -> restore(PersonalDraftNotice.EXAMPLES_CHANGED)
        else -> this
    }
}

class PersonalDraftRequest(private val newKey: () -> String) {
    private var pending: Pair<String, String>? = null

    fun keyFor(input: String): String =
        pending?.takeIf { it.second == input }?.first ?: newKey().also { pending = it to input }

    fun settled(outcome: PersonalDraftOutcome<*>): Boolean {
        val unknown = outcome == PersonalDraftOutcome.Unconfirmed || outcome == PersonalDraftOutcome.InvalidReply ||
            (outcome as? PersonalDraftOutcome.Refused)?.code == "draft_pending"
        if (!unknown) pending = null
        return !unknown
    }
}
