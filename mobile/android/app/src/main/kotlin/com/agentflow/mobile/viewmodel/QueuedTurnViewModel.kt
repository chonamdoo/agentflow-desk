package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.QueuedTurnRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

data class QueuedTurnState(
    val pendingId: String? = null,
    val failedId: String? = null,
    val failure: String? = null,
)

internal fun queuedTurnFailureKo(error: Throwable): String = when ((error as? ParityFailureException)?.code) {
    "owner_required" -> "이 말은 휴대폰에서 바꿀 수 없어요. 컴퓨터에서 해 주세요."
    "unsupported" -> "지금 서버는 줄 선 말을 골라 보낼 수 없어요."
    "already_sent", "queue_item_not_found" -> "이미 보냈거나 지운 말이에요."
    else -> error.message ?: "다시 시도해 주세요."
}

@HiltViewModel
class QueuedTurnViewModel @Inject constructor(
    private val repository: QueuedTurnRepository,
) : ViewModel() {
    private val mutableState = MutableStateFlow(QueuedTurnState())
    val state: StateFlow<QueuedTurnState> = mutableState.asStateFlow()

    fun sendNow(host: HostProfile, sessionId: String, queueId: String, onSettled: () -> Unit) =
        run(queueId, onSettled) { repository.sendNow(host, sessionId, queueId) }

    fun delete(host: HostProfile, sessionId: String, queueId: String, onSettled: () -> Unit) =
        run(queueId, onSettled) { repository.delete(host, sessionId, queueId) }

    private fun run(queueId: String, onSettled: () -> Unit, request: suspend () -> Result<Unit>) {
        if (mutableState.value.pendingId != null) return
        mutableState.value = QueuedTurnState(pendingId = queueId)
        viewModelScope.launch {
            val error = request().exceptionOrNull()
            mutableState.value = QueuedTurnState(
                failedId = queueId.takeIf { error != null },
                failure = error?.let(::queuedTurnFailureKo),
            )
            onSettled()
        }
    }
}
