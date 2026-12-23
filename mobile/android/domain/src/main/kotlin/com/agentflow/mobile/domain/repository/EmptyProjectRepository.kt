package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile

sealed interface EmptyProjectOutcome {
    data class Created(val id: String) : EmptyProjectOutcome

    sealed interface Problem : EmptyProjectOutcome

    data class Refused(val reason: String) : Problem

    data class Unconfirmed(val detail: String?) : Problem
}

interface EmptyProjectRepository {
    suspend fun create(host: HostProfile, name: String): EmptyProjectOutcome
}
