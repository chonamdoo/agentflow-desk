package com.agentflow.mobile.viewmodel

import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

internal data class NoteState(
    val original: String? = null,
    val text: String = "",
    val busy: Boolean = false,
    val saved: Boolean = false,
    val failure: String? = null,
)

internal class ProjectNoteEditor(
    private val scope: CoroutineScope,
    private val access: suspend (ProjectQuery.Note) -> Result<ProjectRecord>,
) {
    private val mutable = MutableStateFlow(NoteState())
    val state = mutable.asStateFlow()
    private var pending: Job? = null

    fun load() {
        val previous = mutable.value
        if (previous.busy || previous.original != null && previous.failure == null) return
        submit(ProjectQuery.Note(), previous)
    }

    fun edit(text: String) {
        val previous = mutable.value
        if (!previous.busy && previous.original != null) mutable.value = previous.copy(text = text, saved = false)
    }

    fun save() {
        val previous = mutable.value
        if (previous.busy || previous.original == null || previous.text == previous.original || previous.failure != null) return
        submit(ProjectQuery.Note(previous.text, previous.original), previous)
    }

    suspend fun store(text: String): Boolean {
        pending?.join()
        val previous = mutable.value
        if (previous.original == null || previous.failure != null) return false
        if (text != previous.original) {
            submit(ProjectQuery.Note(text, previous.original), previous.copy(text = text))
            pending?.join()
        }
        return mutable.value.let { it.failure == null && it.original == text }
    }

    fun erase() = afterPending { empty("") }

    fun eraseSent(sent: String) = afterPending {
        val current = mutable.value
        if (current.original == sent) empty(if (current.text == sent) "" else current.text)
    }

    fun leave(saving: () -> Unit = {}, open: () -> Unit) = afterPending {
        val current = mutable.value
        val unsaved = current.original != null && current.failure == null &&
            current.text.isNotEmpty() && current.text != current.original
        if (unsaved) saving()
        if (!unsaved || store(current.text)) open()
    }

    private fun afterPending(step: suspend () -> Unit) {
        scope.launch {
            while (mutable.value.busy) pending?.join()
            step()
        }
    }

    private fun empty(remaining: String) {
        val previous = mutable.value
        val original = previous.original
        if (previous.failure != null || original == null) return
        if (original.isEmpty()) {
            mutable.value = previous.copy(text = remaining, saved = false)
        } else {
            submit(ProjectQuery.Note("", original), previous, remaining)
        }
    }

    private fun submit(change: ProjectQuery.Note, previous: NoteState, remaining: String? = null) {
        mutable.value = previous.copy(busy = true, failure = null, saved = false)
        pending = scope.launch {
            val response = access(change)
            val stored = response.getOrNull() as? ProjectRecord.Note
            mutable.value = when {
                stored == null -> previous.copy(failure = response.exceptionOrNull()?.message?.takeIf { it.isNotBlank() } ?: "메모를 확인할 수 없습니다.")
                change.text != null -> NoteState(stored.text, remaining ?: stored.text, saved = remaining == null)
                previous.original != null -> NoteState(stored.text, previous.text)
                else -> NoteState(stored.text, stored.text)
            }
        }
    }

    fun clear() {
        pending?.cancel()
        mutable.value = NoteState()
    }
}
