package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.SessionQuestionOption
import com.agentflow.mobile.core.model.WorkTask
import com.agentflow.mobile.core.model.WorkTaskBoard
import com.agentflow.mobile.core.model.WorkTaskRequest
import com.agentflow.mobile.core.model.WorkTaskRequestType
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.core.network.dto.WorkTaskDto
import com.agentflow.mobile.core.network.dto.WorkTasksResponseDto
import com.agentflow.mobile.domain.repository.ParityFailureException
import kotlinx.collections.immutable.toImmutableList

object WorkTaskMapper {
    private const val SCHEMA = "desk-work-tasks/1"

    fun map(dto: WorkTasksResponseDto, expectedSessionId: String): WorkTaskBoard {
        if (dto.schema != SCHEMA || dto.sessionId != expectedSessionId) {
            throw ParityFailureException("invalid_response", "작업 목록을 확인할 수 없습니다. 다시 불러오세요.")
        }
        return WorkTaskBoard(
            sessionId = dto.sessionId,
            revision = dto.revision,
            pmAnswerCount = dto.pm.answerCount,
            tasks = dto.tasks.map(::mapTask).toImmutableList(),
        )
    }

    private fun mapTask(dto: WorkTaskDto) = WorkTask(
        id = dto.id,
        title = dto.title.ifBlank { "제목 없는 작업" },
        status = WorkTaskStatus.fromWire(dto.status),
        reason = dto.reason,
        activity = dto.activity?.trim()?.takeIf { it.isNotEmpty() },
        waitingFor = dto.waitingFor.map { it.title.ifBlank { it.ref } }.filter { it.isNotBlank() }.toImmutableList(),
        todoDone = dto.todo?.done,
        todoTotal = dto.todo?.total,
        sessionId = dto.sessionId?.takeIf { it.isNotBlank() },
        startedAtEpochMs = DeskMappers.parseInstantMs(dto.startedAt),
        endedAtEpochMs = DeskMappers.parseInstantMs(dto.endedAt),
        canResume = dto.canResume,
        request = dto.request?.let { request ->
            WorkTaskRequest(
                id = request.id,
                type = WorkTaskRequestType.fromWire(request.type),
                title = request.title,
                options = request.options.map { SessionQuestionOption(id = it.id, label = it.title.ifBlank { it.id }) }.toImmutableList(),
            )
        },
    )
}
