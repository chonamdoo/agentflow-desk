package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.PM_WORK_TASKS_CAPABILITY_ID
import com.agentflow.mobile.core.model.WorkTaskAttempt
import com.agentflow.mobile.core.model.WorkTaskChoiceOption
import com.agentflow.mobile.core.model.WorkTaskCompletion
import com.agentflow.mobile.core.model.WorkTaskContentFormat
import com.agentflow.mobile.core.model.WorkTaskDetailSnapshot
import com.agentflow.mobile.core.model.WorkTaskItem
import com.agentflow.mobile.core.model.WorkTaskListSnapshot
import com.agentflow.mobile.core.model.WorkTaskPmSummary
import com.agentflow.mobile.core.model.WorkTaskRequestContent
import com.agentflow.mobile.core.model.WorkTaskRequestDetail
import com.agentflow.mobile.core.model.WorkTaskRequestOption
import com.agentflow.mobile.core.model.WorkTaskRequestSummary
import com.agentflow.mobile.core.model.WorkTaskRequestType
import com.agentflow.mobile.core.model.WorkTaskResult
import com.agentflow.mobile.core.model.WorkTaskSelectedChoice
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.core.model.WorkTaskTodoProgress
import com.agentflow.mobile.core.model.WorkTaskWaitingFor
import com.agentflow.mobile.core.network.api.WorkTaskAttemptDto
import com.agentflow.mobile.core.network.api.WorkTaskDetailResponseDto
import com.agentflow.mobile.core.network.api.WorkTaskItemDto
import com.agentflow.mobile.core.network.api.WorkTaskRequestDetailDto
import com.agentflow.mobile.core.network.api.WorkTaskRequestOptionDto
import com.agentflow.mobile.core.network.api.WorkTaskRequestSummaryDto
import com.agentflow.mobile.core.network.api.WorkTaskResultDto
import com.agentflow.mobile.core.network.api.WorkTasksListResponseDto
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement

object PmWorkTasksMapper {
    private val json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    }

    fun isAvailable(capabilities: CapabilitiesSnapshotDto?): Boolean =
        capabilities?.takeIf { it.schema == 1 }
            ?.items?.get(PM_WORK_TASKS_CAPABILITY_ID)?.state == "available"

    fun mapListJson(raw: JsonObject?): WorkTaskListSnapshot? {
        if (raw == null) return null
        val dto = runCatching { json.decodeFromJsonElement<WorkTasksListResponseDto>(raw) }
            .getOrNull() ?: return null
        if (dto.sessionId.isBlank() && dto.tasks.isEmpty()) return null
        return mapList(dto)
    }

    fun mapList(dto: WorkTasksListResponseDto): WorkTaskListSnapshot = WorkTaskListSnapshot(
        schema = dto.schema,
        sessionId = dto.sessionId,
        projectId = dto.projectId,
        revision = dto.revision,
        pm = WorkTaskPmSummary(
            answerCount = dto.pm?.answerCount ?: 0,
            latestAnswerAt = dto.pm?.latestAnswerAt?.takeIf { it.isNotBlank() },
        ),
        tasks = dto.tasks.map(::mapTask).toImmutableList(),
    )

    fun mapDetail(dto: WorkTaskDetailResponseDto): WorkTaskDetailSnapshot {
        val taskDto = dto.task ?: throw IllegalArgumentException("Work task detail missing task")
        val task = mapTask(taskDto)
        return WorkTaskDetailSnapshot(
            task = task,
            request = dto.request?.let { mapRequestDetail(it, task.completion) },
            result = dto.result?.let { mapResult(it, task.completion) },
            attempts = dto.attempts.orEmpty().map(::mapAttempt).toImmutableList(),
        )
    }

    fun mapTask(dto: WorkTaskItemDto): WorkTaskItem = WorkTaskItem(
        id = dto.id,
        ref = dto.ref,
        batchId = dto.batchId,
        kind = dto.kind,
        title = dto.title.ifBlank { dto.ref },
        status = WorkTaskStatus.fromWire(dto.status),
        rawStatus = dto.status,
        reason = dto.reason?.takeIf { it.isNotBlank() },
        activity = dto.activity?.takeIf { it.isNotBlank() },
        completion = WorkTaskCompletion.fromWire(dto.completion),
        waitingFor = dto.waitingFor.map {
            WorkTaskWaitingFor(ref = it.ref, title = it.title.ifBlank { it.ref })
        }.toImmutableList(),
        todo = dto.todo?.let { WorkTaskTodoProgress(done = it.done, total = it.total) },
        provider = dto.provider,
        model = dto.model?.takeIf { it.isNotBlank() },
        effort = dto.effort?.takeIf { it.isNotBlank() },
        attempt = dto.attempt,
        sessionId = dto.sessionId?.takeIf { it.isNotBlank() },
        runId = dto.runId?.takeIf { it.isNotBlank() },
        changedFiles = dto.changedFiles,
        startedAt = dto.startedAt?.takeIf { it.isNotBlank() },
        endedAt = dto.endedAt?.takeIf { it.isNotBlank() },
        elapsedMs = dto.elapsedMs,
        canPause = dto.canPause,
        canResume = dto.canResume,
        request = dto.request?.let(::mapRequestSummary),
    )

    fun mapRequestSummary(dto: WorkTaskRequestSummaryDto): WorkTaskRequestSummary =
        WorkTaskRequestSummary(
            id = dto.id,
            type = WorkTaskRequestType.fromWire(dto.type),
            rawType = dto.type,
            sessionId = dto.sessionId?.takeIf { it.isNotBlank() },
            title = dto.title,
            options = dto.options.map(::mapOption).toImmutableList(),
            createdAt = dto.createdAt?.takeIf { it.isNotBlank() },
        )

    fun mapRequestDetail(
        dto: WorkTaskRequestDetailDto,
        completion: WorkTaskCompletion,
    ): WorkTaskRequestDetail {
        val type = WorkTaskRequestType.fromWire(dto.type)
        return WorkTaskRequestDetail(
            id = dto.id,
            type = type,
            rawType = dto.type,
            sessionId = dto.sessionId?.takeIf { it.isNotBlank() },
            title = dto.title,
            options = dto.options.map(::mapOption).toImmutableList(),
            createdAt = dto.createdAt?.takeIf { it.isNotBlank() },
            content = mapRequestContent(type, completion, dto.content),
        )
    }

    fun mapResult(
        dto: WorkTaskResultDto,
        completion: WorkTaskCompletion,
    ): WorkTaskResult {
        val type = WorkTaskRequestType.fromWire(dto.type)
        return WorkTaskResult(
            type = type,
            rawType = dto.type,
            title = dto.title,
            content = mapRequestContent(type, completion, dto.content),
            choice = dto.choice?.let { WorkTaskSelectedChoice(id = it.id, title = it.title) },
        )
    }

    fun mapAttempt(dto: WorkTaskAttemptDto): WorkTaskAttempt = WorkTaskAttempt(
        attempt = dto.attempt,
        sessionId = dto.sessionId?.takeIf { it.isNotBlank() },
        status = WorkTaskStatus.fromWire(dto.status),
        rawStatus = dto.status,
        reason = dto.reason?.takeIf { it.isNotBlank() },
        startedAt = dto.startedAt?.takeIf { it.isNotBlank() },
        endedAt = dto.endedAt?.takeIf { it.isNotBlank() },
    )

    fun mapRequestContent(
        type: WorkTaskRequestType,
        completion: WorkTaskCompletion,
        raw: JsonElement?,
    ): WorkTaskRequestContent {
        val obj = raw as? JsonObject ?: return WorkTaskRequestContent.Unknown(raw)
        return when (type) {
            WorkTaskRequestType.RESULT -> {
                val optionsArray = obj["options"] as? JsonArray
                if (completion == WorkTaskCompletion.HUMAN_CHOICE || optionsArray != null) {
                    val options = optionsArray.orEmpty().mapNotNull { elem ->
                        val item = elem as? JsonObject ?: return@mapNotNull null
                        WorkTaskChoiceOption(
                            id = item.optionalString("id").orEmpty(),
                            title = item.optionalString("title").orEmpty(),
                            format = WorkTaskContentFormat.fromWire(item.optionalString("format")),
                            content = item.optionalString("content").orEmpty(),
                        )
                    }.toImmutableList()
                    WorkTaskRequestContent.Choice(
                        summary = obj.optionalString("summary"),
                        options = options,
                    )
                } else {
                    WorkTaskRequestContent.Approval(
                        summary = obj.optionalString("summary"),
                        format = WorkTaskContentFormat.fromWire(obj.optionalString("format") ?: "markdown"),
                        content = obj.optionalString("content").orEmpty(),
                    )
                }
            }

            WorkTaskRequestType.QUESTION -> WorkTaskRequestContent.Question(
                context = obj.optionalString("context"),
            )

            WorkTaskRequestType.SEND, WorkTaskRequestType.SEND_CHECK -> {
                val recipients = (obj["recipients"] as? JsonArray).orEmpty().mapNotNull { elem ->
                    (elem as? JsonPrimitive)?.takeIf { it !is JsonNull && it.isString }?.contentOrNull
                }.toImmutableList()
                WorkTaskRequestContent.Send(
                    connectorId = obj.optionalString("connectorId").orEmpty(),
                    kind = obj.optionalString("kind").orEmpty(),
                    accountLabel = obj.optionalString("accountLabel").orEmpty(),
                    botId = obj.optionalString("botId").orEmpty(),
                    recipients = recipients,
                    subject = obj.optionalString("subject"),
                    body = obj.optionalString("body").orEmpty(),
                    threadId = obj.optionalString("threadId"),
                )
            }

            WorkTaskRequestType.UNKNOWN -> WorkTaskRequestContent.Unknown(raw)
        }
    }

    private fun mapOption(dto: WorkTaskRequestOptionDto): WorkTaskRequestOption =
        WorkTaskRequestOption(id = dto.id, title = dto.title)

    private fun JsonObject.optionalString(key: String): String? =
        (this[key] as? JsonPrimitive)
            ?.takeIf { it !is JsonNull && it.isString }
            ?.contentOrNull
}
