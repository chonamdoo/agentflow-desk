package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.PM_WORK_TASKS_CAPABILITY_ID
import com.agentflow.mobile.core.model.SubagentStatus
import com.agentflow.mobile.core.model.SubagentWaitingKind
import com.agentflow.mobile.core.model.WORK_TASK_SKILL_EVIDENCE_SCHEMA
import com.agentflow.mobile.core.model.WorkTaskAttempt
import com.agentflow.mobile.core.model.WorkTaskChildItem
import com.agentflow.mobile.core.model.WorkTaskChildrenCounts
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
import com.agentflow.mobile.core.model.WorkTaskSkillDeliveryChannel
import com.agentflow.mobile.core.model.WorkTaskSkillDeliveryStatus
import com.agentflow.mobile.core.model.WorkTaskSkillEvidence
import com.agentflow.mobile.core.model.WorkTaskSkillEvidenceCounts
import com.agentflow.mobile.core.model.WorkTaskSkillEvidenceEntry
import com.agentflow.mobile.core.model.WorkTaskSkillTransport
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.core.model.WorkTaskTeamState
import com.agentflow.mobile.core.model.WorkTaskTeamStopReason
import com.agentflow.mobile.core.model.WorkTaskTeamSummary
import com.agentflow.mobile.core.model.WorkTaskTodoProgress
import com.agentflow.mobile.core.model.WorkTaskUnblockTarget
import com.agentflow.mobile.core.model.WorkTaskWaitingFor
import com.agentflow.mobile.core.network.api.WorkTaskAttemptDto
import com.agentflow.mobile.core.network.api.WorkTaskChildItemDto
import com.agentflow.mobile.core.network.api.WorkTaskChildrenCountsDto
import com.agentflow.mobile.core.network.api.WorkTaskDetailResponseDto
import com.agentflow.mobile.core.network.api.WorkTaskItemDto
import com.agentflow.mobile.core.network.api.WorkTaskRequestDetailDto
import com.agentflow.mobile.core.network.api.WorkTaskRequestOptionDto
import com.agentflow.mobile.core.network.api.WorkTaskRequestSummaryDto
import com.agentflow.mobile.core.network.api.WorkTaskResultDto
import com.agentflow.mobile.core.network.api.WorkTaskTeamSummaryDto
import com.agentflow.mobile.core.network.api.WorkTasksListResponseDto
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.intOrNull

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
            children = dto.pm?.children?.let(::mapChildrenCounts),
            team = dto.pm?.team?.let(::mapTeamSummary),
            unobserved = dto.pm?.unobserved.orEmpty()
                .map { it.trim() }
                .filter { it.isNotEmpty() }
                .distinct()
                .toImmutableList(),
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
            childItems = dto.childItems.mapNotNull(::mapChildItem).toImmutableList(),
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
        unblock = WorkTaskUnblockTarget.fromWire(dto.unblock),
        children = dto.children?.let(::mapChildrenCounts),
        team = dto.team?.let(::mapTeamSummary),
        unobserved = dto.unobserved
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .distinct()
            .toImmutableList(),
        request = dto.request?.let(::mapRequestSummary),
        skillEvidence = parseSkillEvidence(dto.skillEvidence),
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
        skillEvidence = parseSkillEvidence(dto.skillEvidence),
    )

    private fun mapChildrenCounts(dto: WorkTaskChildrenCountsDto): WorkTaskChildrenCounts =
        WorkTaskChildrenCounts(
            running = dto.running.coerceAtLeast(0),
            waiting = dto.waiting.coerceAtLeast(0),
            blocked = dto.blocked.coerceAtLeast(0),
            done = dto.done.coerceAtLeast(0),
            failed = dto.failed.coerceAtLeast(0),
            cancelled = dto.cancelled.coerceAtLeast(0),
            unconfirmed = dto.unconfirmed.coerceAtLeast(0),
        )

    private fun mapTeamSummary(dto: WorkTaskTeamSummaryDto): WorkTaskTeamSummary =
        WorkTaskTeamSummary(
            state = WorkTaskTeamState.fromWire(dto.state),
            rawState = dto.state,
            stopReason = WorkTaskTeamStopReason.fromWire(dto.stopReason),
            rawStopReason = dto.stopReason?.trim()?.takeIf { it.isNotEmpty() },
            usedTokens = dto.usedTokens.coerceAtLeast(0L),
            limitTokens = dto.limitTokens.coerceAtLeast(0L),
            usageComplete = dto.usageComplete,
        )

    private fun mapChildItem(dto: WorkTaskChildItemDto): WorkTaskChildItem? {
        val cleanId = dto.id.trim()
        if (cleanId.isEmpty()) return null
        return WorkTaskChildItem(
            id = cleanId,
            parentId = dto.parentId?.trim()?.takeIf { it.isNotEmpty() },
            title = dto.title.trim().ifEmpty { dto.role?.trim().orEmpty().ifEmpty { cleanId } },
            role = dto.role?.trim()?.takeIf { it.isNotEmpty() },
            model = dto.model?.trim()?.takeIf { it.isNotEmpty() },
            status = SubagentStatus.fromWire(dto.status),
            rawStatus = dto.status,
            waiting = SubagentWaitingKind.fromWire(dto.waiting),
            unconfirmed = dto.unconfirmed,
            summary = dto.summary?.trim()?.takeIf { it.isNotEmpty() },
            totalTokens = dto.totalTokens?.takeIf { it >= 0L },
            startedAt = dto.startedAt?.trim()?.takeIf { it.isNotEmpty() },
            endedAt = dto.endedAt?.trim()?.takeIf { it.isNotEmpty() },
        )
    }

    private val SKILL_MCP_NAME_RE = Regex("^[a-z0-9-]{1,64}$")
    private val SAFE_PROVIDER_ID_RE = Regex("^[a-z0-9][a-z0-9._-]{0,63}$")
    private val SAFE_REASON_CODE_RE = Regex("^[a-z0-9][a-z0-9_:-]{0,63}$")
    private val CATALOG_SOURCE_RE = Regex("^[a-z0-9][a-z0-9._:-]{0,63}$")
    private val LOWER_HEX_64_RE = Regex("^[0-9a-f]{64}$")
    private const val HOST_META_MAX_BYTES = 64

    private fun isSafeCatalogSource(value: String): Boolean =
        value.toByteArray(Charsets.UTF_8).size <= HOST_META_MAX_BYTES &&
            CATALOG_SOURCE_RE.matches(value) &&
            !value.contains("..")

    private fun isSafeCatalogVersion(value: String): Boolean =
        value.isNotEmpty() &&
            value.toByteArray(Charsets.UTF_8).size <= HOST_META_MAX_BYTES &&
            value != "." &&
            !value.contains("..") &&
            !value.contains('/') &&
            !value.contains('\\') &&
            value.none { ch ->
                ch.isWhitespace() ||
                    ch == '<' ||
                    ch == '>' ||
                    ch.isISOControl() ||
                    Character.getType(ch) == Character.FORMAT.toInt()
            }

    private fun isSafeProviderId(value: String): Boolean =
        SAFE_PROVIDER_ID_RE.matches(value) && !value.contains("..")

    private fun isSafeReasonCode(value: String): Boolean =
        SAFE_REASON_CODE_RE.matches(value) && !value.contains("..")

    fun parseSkillEvidence(raw: JsonElement?): WorkTaskSkillEvidence? {
        val obj = raw as? JsonObject ?: return null
        if (obj.exactInt("schema") != WORK_TASK_SKILL_EVIDENCE_SCHEMA) return null
        val status = WorkTaskSkillDeliveryStatus.fromWire(obj.optionalString("status")) ?: return null
        val attempt = obj.exactInt("attempt")?.takeIf { it > 0 } ?: return null
        if (obj.exactBoolean("workerReadConfirmed") != false) return null
        if (obj.optionalString("workerReadStatus") != "unobservable") return null
        val resumed = obj.exactBoolean("resumed") ?: return null
        val compacted = obj.exactBoolean("compacted") ?: return null
        val promptDispatched = obj.exactBoolean("promptDispatched") ?: return null
        val inlineBodiesSent = obj.exactBoolean("inlineBodiesSent") ?: return null
        val promptTruncated = obj.exactBoolean("promptTruncated") ?: return null
        val catalogAttached = obj.exactBoolean("catalogAttached") ?: return null
        val catalogUnobservable = obj.exactBoolean("catalogUnobservable") ?: return null
        val eventsTruncated = obj.exactBoolean("eventsTruncated") ?: return null
        val revoked = obj.exactBoolean("revoked") ?: return null
        val revokedWithPendingReads = obj.exactBoolean("revokedWithPendingReads") ?: return null
        val countsObj = obj["counts"] as? JsonObject ?: return null
        val counts = parseSkillEvidenceCounts(countsObj) ?: return null
        val skillsArr = obj["skills"] as? JsonArray ?: return null
        val skills = mutableListOf<WorkTaskSkillEvidenceEntry>()
        for (elem in skillsArr) {
            val entry = parseSkillEvidenceEntry(elem as? JsonObject ?: return null) ?: return null
            skills.add(entry)
        }
        val reason = obj.optionalString("reason")?.takeIf(::isSafeReasonCode)
        val turnId = obj.optionalString("turnId")?.takeIf { it.isNotEmpty() && it.length <= 128 }
        val provider = obj.optionalString("provider")?.takeIf(::isSafeProviderId) ?: "unknown"
        val transport = WorkTaskSkillTransport.fromWire(obj.optionalString("skillTransport"))
        val snapshotSha256 = obj.optionalString("snapshotSha256")?.takeIf(LOWER_HEX_64_RE::matches)
        val projectApprovalVersion = obj.exactInt("projectApprovalVersion")?.takeIf { it > 0 }
        return WorkTaskSkillEvidence(
            schema = WORK_TASK_SKILL_EVIDENCE_SCHEMA,
            status = status,
            reason = reason,
            attempt = attempt,
            turnId = turnId,
            provider = provider,
            skillTransport = transport,
            resumed = resumed,
            compacted = compacted,
            promptDispatched = promptDispatched,
            inlineBodiesSent = inlineBodiesSent,
            promptTruncated = promptTruncated,
            catalogAttached = catalogAttached,
            catalogUnobservable = catalogUnobservable,
            eventsTruncated = eventsTruncated,
            revoked = revoked,
            revokedWithPendingReads = revokedWithPendingReads,
            snapshotSha256 = snapshotSha256,
            projectApprovalVersion = projectApprovalVersion,
            workerReadConfirmed = false,
            workerReadStatus = "unobservable",
            counts = counts,
            skills = skills.toImmutableList(),
        )
    }

    private fun parseSkillEvidenceCounts(obj: JsonObject): WorkTaskSkillEvidenceCounts? {
        return WorkTaskSkillEvidenceCounts(
            listAllowedCount = obj.exactNonNegativeInt("listAllowedCount") ?: return null,
            listDeniedCount = obj.exactNonNegativeInt("listDeniedCount") ?: return null,
            bodyReadAllowedCount = obj.exactNonNegativeInt("bodyReadAllowedCount") ?: return null,
            bodyReadDeniedCount = obj.exactNonNegativeInt("bodyReadDeniedCount") ?: return null,
            bodyDeliveredAllowedCount = obj.exactNonNegativeInt("bodyDeliveredAllowedCount") ?: return null,
            bodyDeliveredDeniedCount = obj.exactNonNegativeInt("bodyDeliveredDeniedCount") ?: return null,
            refReadAllowedCount = obj.exactNonNegativeInt("refReadAllowedCount") ?: return null,
            refReadDeniedCount = obj.exactNonNegativeInt("refReadDeniedCount") ?: return null,
            refDeliveredAllowedCount = obj.exactNonNegativeInt("refDeliveredAllowedCount") ?: return null,
            refDeliveredDeniedCount = obj.exactNonNegativeInt("refDeliveredDeniedCount") ?: return null,
            otherReadDeniedCount = obj.exactNonNegativeInt("otherReadDeniedCount") ?: return null,
            otherDeliveredDeniedCount = obj.exactNonNegativeInt("otherDeliveredDeniedCount") ?: return null,
            unmatchedDeliveryCount = obj.exactNonNegativeInt("unmatchedDeliveryCount") ?: return null,
            pendingReadCount = obj.exactNonNegativeInt("pendingReadCount") ?: return null,
        )
    }

    private fun parseSkillEvidenceEntry(obj: JsonObject): WorkTaskSkillEvidenceEntry? {
        val skillId = obj.optionalString("skillId")?.takeIf(SKILL_MCP_NAME_RE::matches) ?: return null
        val status = WorkTaskSkillDeliveryStatus.fromWire(obj.optionalString("status")) ?: return null
        val bodyStatus = WorkTaskSkillDeliveryStatus.fromWire(obj.optionalString("bodyStatus")) ?: return null
        val hostRead = obj.exactBoolean("hostRead") ?: return null
        val bodyDeliveredToWorker = obj.exactBoolean("bodyDeliveredToWorker") ?: return null
        if (obj.exactBoolean("workerReadConfirmed") != false) return null
        if (obj.optionalString("workerReadStatus") != "unobservable") return null
        val missing = obj.exactBoolean("missing") ?: return null
        val truncated = obj.exactBoolean("truncated") ?: return null
        val unobservable = obj.exactBoolean("unobservable") ?: return null
        val referenceStatus = WorkTaskSkillDeliveryStatus.fromWire(obj.optionalString("referenceStatus"))
        val deliveryChannel = WorkTaskSkillDeliveryChannel.fromWire(obj.optionalString("deliveryChannel"))
        val rawSource = obj.optionalString("source")?.takeIf(::isSafeCatalogSource)
        val rawVersion = obj.optionalString("version")?.takeIf(::isSafeCatalogVersion)
        val rawApprovalVersion = obj.exactInt("approvalVersion")?.takeIf { it > 0 }
        val rawBodyBytes = obj.exactNonNegativeInt("bodyBytes")
        val rawBodySha256 = obj.optionalString("bodySha256")?.takeIf(LOWER_HEX_64_RE::matches)
        val rawReferenceBytes = obj.exactNonNegativeInt("referenceBytes")
        val reason = obj.optionalString("reason")?.takeIf(::isSafeReasonCode)
        val bodyDelivered = bodyStatus == WorkTaskSkillDeliveryStatus.DELIVERED
        val referenceDelivered = referenceStatus == WorkTaskSkillDeliveryStatus.DELIVERED
        val hasSource = bodyDelivered || (
            deliveryChannel == WorkTaskSkillDeliveryChannel.INLINE_BODY &&
                bodyDeliveredToWorker &&
                !missing &&
                status != WorkTaskSkillDeliveryStatus.FAILED
            )
        return WorkTaskSkillEvidenceEntry(
            skillId = skillId,
            status = status,
            bodyStatus = bodyStatus,
            referenceStatus = referenceStatus,
            source = if (hasSource) rawSource else null,
            version = if (hasSource) rawVersion else null,
            approvalVersion = if (bodyDelivered) rawApprovalVersion else null,
            bodyBytes = if (bodyDelivered) rawBodyBytes else null,
            bodySha256 = if (bodyDelivered) rawBodySha256 else null,
            referenceBytes = if (referenceDelivered) rawReferenceBytes else null,
            reason = reason,
            deliveryChannel = deliveryChannel,
            hostRead = hostRead,
            bodyDeliveredToWorker = bodyDeliveredToWorker,
            workerReadConfirmed = false,
            workerReadStatus = "unobservable",
            missing = missing,
            truncated = truncated,
            unobservable = unobservable,
        )
    }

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

    private fun JsonObject.exactBoolean(key: String): Boolean? =
        (this[key] as? JsonPrimitive)
            ?.takeIf { it !is JsonNull && !it.isString }
            ?.booleanOrNull

    private fun JsonObject.exactInt(key: String): Int? =
        (this[key] as? JsonPrimitive)
            ?.takeIf { it !is JsonNull && !it.isString }
            ?.intOrNull

    private fun JsonObject.exactNonNegativeInt(key: String): Int? =
        exactInt(key)?.takeIf { it >= 0 }
}
