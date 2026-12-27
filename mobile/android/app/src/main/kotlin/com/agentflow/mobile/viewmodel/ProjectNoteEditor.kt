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
    val deleted: Boolean = false,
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
        if (!previous.busy && previous.original != null) mutable.value = previous.copy(text = text, saved = false, deleted = false)
    }

    fun save() {
        val previous = mutable.value
        if (previous.busy || previous.original == null || previous.text == previous.original || previous.failure != null) return
        submit(ProjectQuery.Note(previous.text, previous.original), previous)
    }

    fun delete() {
        val previous = mutable.value
        val stored = previous.original ?: return
        if (previous.busy || previous.failure != null || (stored.isEmpty() && previous.text.isEmpty())) return
        submit(ProjectQuery.Note("", stored), previous)
    }

    private fun submit(change: ProjectQuery.Note, previous: NoteState) {
        mutable.value = previous.copy(busy = true, failure = null, saved = false, deleted = false)
        pending = scope.launch {
            val response = access(change)
            val stored = response.getOrNull() as? ProjectRecord.Note
            val isDelete = change.text?.isEmpty() == true && previous.original.orEmpty().isNotEmpty()
            mutable.value = when {
                stored == null -> previous.copy(failure = response.exceptionOrNull()?.message?.takeIf { it.isNotBlank() } ?: "메모를 확인할 수 없습니다.")
                change.text != null -> NoteState(stored.text, stored.text, saved = !isDelete, deleted = isDelete)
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
