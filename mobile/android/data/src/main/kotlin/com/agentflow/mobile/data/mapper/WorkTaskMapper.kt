package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.SessionQuestionOption
import com.agentflow.mobile.core.model.WorkChoice
import com.agentflow.mobile.core.model.WorkDocument
import com.agentflow.mobile.core.model.WorkDocumentFormat
import com.agentflow.mobile.core.model.WorkPlan
import com.agentflow.mobile.core.model.WorkPlanItem
import com.agentflow.mobile.core.model.WorkTask
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskBoard
import com.agentflow.mobile.core.model.WorkTaskDetail
import com.agentflow.mobile.core.model.WorkTaskOutcome
import com.agentflow.mobile.core.model.WorkTaskRequest
import com.agentflow.mobile.core.model.WorkTaskRequestType
import com.agentflow.mobile.core.model.WorkTaskReview
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.core.network.dto.WorkPlanDto
import com.agentflow.mobile.core.network.dto.WorkTaskAnswerDto
import com.agentflow.mobile.core.network.dto.WorkTaskAnswerRequestDto
import com.agentflow.mobile.core.network.dto.WorkTaskDetailDto
import com.agentflow.mobile.core.network.dto.WorkTaskDto
import com.agentflow.mobile.core.network.dto.WorkTasksResponseDto
import com.agentflow.mobile.domain.repository.ParityFailureException
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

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
            projectId = dto.projectId,
        )
    }

    fun mapDetail(dto: WorkTaskDetailDto, expectedTaskId: String): WorkTaskDetail {
        if (dto.task.id != expectedTaskId) {
            throw ParityFailureException("invalid_response", "작업 내용을 확인할 수 없습니다. 다시 불러오세요.")
        }
        val request = dto.request
        return WorkTaskDetail(
            taskId = dto.task.id,
            requestId = request?.id,
            review = request?.let { review(it.type, it.content) },
            context = ((request?.content as? JsonObject)?.get("context") as? JsonPrimitive)?.text(),
            outcome = dto.result?.let { WorkTaskOutcome(it.title, review(it.type, it.content), it.choice?.id) },
            received = received(request?.content),
        )
    }

    private fun received(content: JsonElement?): String? {
        if (content !is JsonObject) return content.text()
        return listOf("summary", "body", "message").mapNotNull { content[it].text() }.distinct().joinToString("\n\n").ifEmpty { null }
    }

    fun mapPlan(dto: WorkPlanDto): WorkPlan {
        val titles = dto.slices.associate { it.ref to (it.title?.takeIf(String::isNotBlank) ?: it.ref) }
        return WorkPlan(
            batchId = dto.batchId,
            items = dto.slices.map { item ->
                WorkPlanItem(
                    ref = item.ref,
                    title = titles.getValue(item.ref),
                    goal = item.task.trim(),
                    completion = item.completion ?: "checks",
                    after = item.dependsOn.map { titles[it] ?: it }.toImmutableList(),
                    check = item.acceptanceCommand?.takeIf(String::isNotBlank),
                    files = item.ownedPaths.toImmutableList(),
                )
            }.toImmutableList(),
        )
    }

    fun answerRequest(requestId: String, answer: WorkTaskAnswer) = WorkTaskAnswerRequestDto(
        requestId,
        when (answer) {
            is WorkTaskAnswer.Choose -> WorkTaskAnswerDto("answer", answers = mapOf("choice" to listOf(answer.choiceId)))
            is WorkTaskAnswer.Revise -> WorkTaskAnswerDto("answer", answers = mapOf("feedback" to listOf(answer.text)))
            WorkTaskAnswer.Approve -> WorkTaskAnswerDto("approval", decision = "allow_once")
            is WorkTaskAnswer.Deny -> WorkTaskAnswerDto("approval", decision = "deny", message = answer.message)
        },
    )

    private fun review(type: String, raw: JsonElement?): WorkTaskReview? {
        val content = raw as? JsonObject ?: return null
        return when (WorkTaskRequestType.fromWire(type)) {
            WorkTaskRequestType.RESULT -> if ("options" in content) choiceReview(content) else approvalReview(content)
            WorkTaskRequestType.SEND, WorkTaskRequestType.SEND_CHECK -> sendReview(content)
            WorkTaskRequestType.QUESTION, WorkTaskRequestType.UNKNOWN -> null
        }
    }

    private fun approvalReview(content: JsonObject): WorkTaskReview? {
        if (!content.isTextOrMissing("summary")) return null
        return document(content)?.let { WorkTaskReview.Approval(content["summary"].text(), it) }
    }

    private fun choiceReview(content: JsonObject): WorkTaskReview? {
        if (!content.isTextOrMissing("summary")) return null
        val offered = content["options"] as? JsonArray ?: return null
        val choices = offered.map { raw ->
            val option = raw as? JsonObject ?: return null
            WorkChoice(
                id = option["id"].text() ?: return null,
                title = option["title"].text() ?: return null,
                document = document(option) ?: return null,
            )
        }
        if (choices.isEmpty() || choices.distinctBy { it.id }.size != choices.size) return null
        return WorkTaskReview.Choice(content["summary"].text(), choices.toImmutableList())
    }

    private fun sendReview(content: JsonObject): WorkTaskReview? {
        if (!content.isTextOrMissing("subject") || !content.isTextOrMissing("threadId")) return null
        val recipients = (content["recipients"] as? JsonArray)?.map { it.text() ?: return null } ?: return null
        if (recipients.isEmpty()) return null
        return WorkTaskReview.Send(
            account = content["accountLabel"].text() ?: return null,
            recipients = recipients.toImmutableList(),
            subject = content["subject"].text(),
            body = content["body"].text() ?: return null,
            threadId = content["threadId"].text(),
        )
    }

    private fun document(content: JsonObject): WorkDocument? {
        val format = WorkDocumentFormat.entries.firstOrNull { it.wire == content["format"].text() } ?: return null
        return content["content"].text()?.let { WorkDocument(format, it) }
    }

    private fun JsonObject.isTextOrMissing(key: String): Boolean {
        val value = this[key] ?: return true
        return value is JsonNull || (value is JsonPrimitive && value.isString)
    }

    private fun JsonElement?.text(): String? = (this as? JsonPrimitive)?.takeIf { it.isString }?.content?.takeIf { it.isNotBlank() }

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
        batchId = dto.batchId,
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
