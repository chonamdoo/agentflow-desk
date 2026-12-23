package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.domain.repository.ThinkRepository
import com.agentflow.mobile.domain.repository.ThinkStart
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

internal data class ThinkSlot(val host: HostProfile, val project: String)

internal data class ThinkMemoState(
    val sending: Set<ThinkSlot> = emptySet(),
    val failures: Map<ThinkSlot, String> = emptyMap(),
)

@HiltViewModel
class ThinkMemoViewModel @Inject constructor(
    private val repository: ThinkRepository,
) : ViewModel() {
    private val mutable = MutableStateFlow(ThinkMemoState())
    internal val state = mutable.asStateFlow()
    private val screens = mutableMapOf<ThinkSlot, (String) -> Unit>()

    internal fun memoShown(slot: ThinkSlot, open: (String) -> Unit) {
        screens[slot] = open
    }

    internal fun memoHidden(slot: ThinkSlot, open: (String) -> Unit) {
        if (screens[slot] === open) screens.remove(slot)
    }

    internal fun forgetFailure(slot: ThinkSlot) {
        mutable.update { it.copy(failures = it.failures - slot) }
    }

    internal fun start(slot: ThinkSlot, editor: ProjectNoteEditor, changed: () -> Unit) {
        val sent = editor.state.value.text
        val prompt = sent.trim()
        if (prompt.isEmpty() || slot in mutable.value.sending) return
        mutable.update { it.copy(sending = it.sending + slot, failures = it.failures - slot) }
        viewModelScope.launch {
            try {
                if (!editor.store(sent)) return@launch
                when (val result = repository.start(slot.host, prompt)) {
                    is ThinkStart.Started -> {
                        editor.eraseSent(sent)
                        changed()
                        screens[slot]?.invoke(result.sessionId)
                    }
                    is ThinkStart.Refused -> fail(slot, "생각 정리를 시작하지 못했습니다. ${result.reason}")
                    ThinkStart.NoAnswer -> {
                        fail(slot, "응답을 받지 못했어요. 대화가 시작됐을 수 있으니 지난 생각 정리를 확인해 주세요.")
                        changed()
                    }
                }
            } finally {
                mutable.update { it.copy(sending = it.sending - slot) }
            }
        }
    }

    private fun fail(slot: ThinkSlot, message: String) {
        mutable.update { it.copy(failures = it.failures + (slot to message)) }
    }
}
