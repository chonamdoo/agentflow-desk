package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ThinkSessionRow
import com.agentflow.mobile.core.network.dto.SessionDto

internal object ThinkMapper {
    private val everydayModes = setOf("general", "ideation", "doc")
    private const val ROW_LIMIT = 5

    fun recent(sessions: List<SessionDto>): List<ThinkSessionRow> =
        sessions.asReversed()
            .filter {
                it.sessionMode in everydayModes && it.projectId.isNullOrBlank() &&
                    it.archivedAt.isNullOrBlank() && it.id.isNotBlank()
            }
            .take(ROW_LIMIT)
            .map {
                ThinkSessionRow(
                    sessionId = it.id,
                    title = it.title?.takeIf(String::isNotBlank)
                        ?: it.purpose?.takeIf(String::isNotBlank)
                        ?: "제목 없는 대화",
                    updatedAtEpochMs = DeskMappers.parseInstantMs(it.updatedAt)
                        ?: DeskMappers.parseInstantMs(it.createdAt)
                        ?: 0L,
                )
            }
}
