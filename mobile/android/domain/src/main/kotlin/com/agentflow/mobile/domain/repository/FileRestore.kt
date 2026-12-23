package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile

enum class RestoreBlock { NOT_AVAILABLE, BUSY, NO_ANSWER_YET, ARCHIVED, FOLDER_REMOVED }

data class RestorePoint(val turnId: String, val title: String, val atEpochMs: Long?)

data class RestoreTimeline(val points: List<RestorePoint>, val block: RestoreBlock?)

sealed interface RestoreResult {
    data class Done(val restored: Int, val deleted: Int) : RestoreResult

    data class Refused(val reason: String) : RestoreResult

    data object Unknown : RestoreResult
}

interface FileRestore {
    suspend fun timeline(host: HostProfile, session: String): Result<RestoreTimeline>

    suspend fun restore(host: HostProfile, session: String, turnId: String): RestoreResult
}
