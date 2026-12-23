package com.agentflow.mobile.viewmodel

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class LimitStop(
    val resetsAt: String?,
    val resetsAtEpochMs: Long?,
    val resumedWhenStopped: Boolean? = null,
    val serial: Long = 0L,
)

internal class LimitStops(private val scope: CoroutineScope, private val autoRetry: suspend () -> Boolean?) {
    private val mutable = MutableStateFlow<Map<String, LimitStop>>(emptyMap())
    val state: StateFlow<Map<String, LimitStop>> = mutable.asStateFlow()
    private var serial = 0L
    private var connection = 0L

    fun stopped(event: DeskRealtimeEvent.ProviderLimitReached) {
        val stop = LimitStop(event.resetsAt, event.resetsAtEpochMs, serial = ++serial)
        mutable.update { it + (event.sessionId to stop) }
        if (event.replayed) return
        val heardOn = connection
        scope.launch {
            val enabled = autoRetry() ?: return@launch
            mutable.update { stops ->
                if (heardOn != connection || stops[event.sessionId]?.serial != stop.serial) {
                    stops
                } else {
                    stops + (event.sessionId to stop.copy(resumedWhenStopped = enabled))
                }
            }
        }
    }

    fun connectionChanged() {
        connection += 1
        mutable.update { stops -> stops.mapValues { it.value.copy(resumedWhenStopped = null) } }
    }

    fun clear() {
        connection += 1
        mutable.value = emptyMap()
    }
}

internal fun resumesAfterLimit(whenStopped: Boolean?, now: Boolean?): Boolean? = when {
    whenStopped == false -> false
    whenStopped == true && now == true -> true
    else -> null
}
