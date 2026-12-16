package com.agentflow.mobile.ui.components

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.agentflow.mobile.core.model.ComposerUsage
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive

internal data class ComposerUsageScope(
    val hostId: String,
    val baseUrl: String,
    val pairedAt: Long,
    val sessionId: String,
)

internal class ComposerUsageState(private val scope: ComposerUsageScope) {
    data class Reading(val usage: ComposerUsage, val stale: Boolean = false)

    private var pending: Any? = null
    var reading by mutableStateOf<Reading?>(null)
        private set

    suspend fun refresh(read: suspend (String) -> Result<ComposerUsage>) {
        val request = Any()
        pending = request
        val result = read(scope.sessionId)
        currentCoroutineContext().ensureActive()
        if (pending !== request) return
        pending = null
        reading = result.fold(
            onSuccess = { Reading(it) },
            onFailure = { reading?.copy(stale = true) },
        )
    }
}
