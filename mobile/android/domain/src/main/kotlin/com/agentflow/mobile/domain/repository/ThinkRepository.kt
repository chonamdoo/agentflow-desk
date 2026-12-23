package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile

sealed interface ThinkStart {
    data class Started(val sessionId: String) : ThinkStart
    data class Refused(val reason: String) : ThinkStart
    data object NoAnswer : ThinkStart
}

interface ThinkRepository {
    suspend fun start(host: HostProfile, text: String): ThinkStart
}
