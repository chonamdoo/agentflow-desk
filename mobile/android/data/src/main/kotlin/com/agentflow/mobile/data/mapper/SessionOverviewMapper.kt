package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ArtifactHtmlPreview
import com.agentflow.mobile.core.model.HtmlPreviewNode
import com.agentflow.mobile.core.model.HtmlResultPreview
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionDiffSummary
import com.agentflow.mobile.core.model.SessionFlowSnapshot
import com.agentflow.mobile.core.model.SessionFlowStep
import com.agentflow.mobile.core.model.SessionFlowStepState
import com.agentflow.mobile.core.model.SessionGithubIssueSummary
import com.agentflow.mobile.core.model.SessionGithubLinks
import com.agentflow.mobile.core.model.SessionGithubPrSummary
import com.agentflow.mobile.core.model.SessionHtmlArtifacts
import com.agentflow.mobile.core.model.SessionOverviewFormatter
import com.agentflow.mobile.core.model.SessionScheduleDraft
import com.agentflow.mobile.core.model.SessionScheduleItem
import com.agentflow.mobile.core.model.SessionSchedulesSnapshot
import com.agentflow.mobile.core.network.dto.ArtifactResponseDto
import com.agentflow.mobile.core.network.dto.DiffResultDto
import com.agentflow.mobile.core.network.dto.SessionFlowResponseDto
import com.agentflow.mobile.core.network.dto.SessionGithubResponseDto
import com.agentflow.mobile.core.network.dto.SessionSchedulesResponseDto
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull

object SessionOverviewMapper {
    private val json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    }
    private val nonNegativeIntRegex = Regex("^[0-9]+$")
    private val artifactPreviewKeys = setOf(
        "artifactId",
        "sessionId",
        "itemId",
        "title",
        "rawSource",
        "htmlPreview",
    )
    private val htmlPreviewRequiredKeys = setOf("schema", "supported", "nodes", "strippedCount")
    private val htmlPreviewAllowedKeys = htmlPreviewRequiredKeys + setOf("truncated", "unsupportedReason")
    private val headingNodeKeys = setOf("kind", "level", "text")
    private val textNodeKeys = setOf("kind", "text")
    private val listNodeKeys = setOf("kind", "ordered", "items")
    private val tableNodeRequiredKeys = setOf("kind", "headers", "rows")
    private val tableNodeAllowedKeys = tableNodeRequiredKeys + setOf("caption")
    private val dividerNodeKeys = setOf("kind")

    fun mapFlow(dto: SessionFlowResponseDto?): SessionFlowSnapshot {
        val steps = dto?.steps.orEmpty()
            .mapNotNull { step ->
                val title = step.label.trim().ifEmpty { step.title.trim() }
                if (title.isEmpty()) return@mapNotNull null
                val owner = step.ownerName.trim().ifEmpty { step.owner.trim() }
                SessionFlowStep(
                    title = title,
                    owner = owner,
                    state = SessionFlowStepState.fromWire(step.status ?: step.state),
                    id = step.id.trim(),
                    ownerKind = step.ownerKind.trim(),
                    providerId = step.providerId?.trim().orEmpty(),
                )
            }
        return SessionFlowSnapshot(
            steps = steps,
            sessionId = dto?.sessionId?.trim().orEmpty(),
            editable = dto?.editable == true,
        )
    }

    fun mapArtifacts(dtos: List<ArtifactResponseDto>?): List<SessionArtifactSummary> =
        dtos.orEmpty()
            .mapNotNull { dto ->
                val id = dto.id.trim()
                val name = dto.name.trim()
                if (id.isEmpty() || name.isEmpty()) return@mapNotNull null
                val kind = dto.kind.trim()
                val mediaType = dto.mediaType.trim()
                SessionArtifactSummary(
                    id = id,
                    kind = kind,
                    name = name,
                    mediaType = mediaType,
                    sizeBytes = dto.sizeBytes.coerceAtLeast(0L),
                    createdAt = dto.createdAt.trim(),
                    isExecutable = SessionOverviewFormatter.isExecutableArtifact(
                        name = name,
                        mediaType = mediaType,
                        kind = kind,
                        path = dto.path,
                        serverFlag = dto.isExecutable,
                    ),
                    sha256 = dto.sha256?.trim()?.takeIf { it.isNotEmpty() },
                    projectId = dto.projectId?.trim()?.takeIf { it.isNotEmpty() },
                    sessionId = dto.sessionId?.trim()?.takeIf { it.isNotEmpty() },
                    threadId = dto.threadId?.trim()?.takeIf { it.isNotEmpty() },
                    itemId = dto.itemId?.trim()?.takeIf { it.isNotEmpty() },
                )
            }

    fun parseArtifactHtmlPreview(
        obj: JsonObject?,
        expectedArtifactId: String,
        expectedSessionId: String,
        expectedItemId: String,
    ): ArtifactHtmlPreview? {
        if (obj == null) return null
        if (obj.keys != artifactPreviewKeys) return null
        val artifactId = obj.strictString("artifactId") ?: return null
        val sessionId = obj.strictString("sessionId") ?: return null
        val itemId = obj.strictString("itemId") ?: return null
        val title = obj.strictString("title") ?: return null
        val rawSource = obj.strictString("rawSource") ?: return null
        if (artifactId != expectedArtifactId || sessionId != expectedSessionId || itemId != expectedItemId) {
            return null
        }
        if (rawSource.contains('\u0000')) return null
        if (rawSource.toByteArray(Charsets.UTF_8).size > SessionHtmlArtifacts.MAX_PREVIEW_BYTES) {
            return null
        }
        val previewObj = obj["htmlPreview"] as? JsonObject ?: return null
        val htmlPreview = parseStrictHtmlResultPreview(previewObj) ?: return null
        return ArtifactHtmlPreview(
            artifactId = artifactId,
            sessionId = sessionId,
            itemId = itemId,
            title = title,
            rawSource = rawSource,
            htmlPreview = htmlPreview,
        )
    }

    private fun parseStrictHtmlResultPreview(obj: JsonObject): HtmlResultPreview? {
        if (!obj.keys.containsAll(htmlPreviewRequiredKeys)) return null
        if (!htmlPreviewAllowedKeys.containsAll(obj.keys)) return null
        val schema = obj.strictString("schema") ?: return null
        if (schema != SessionHtmlArtifacts.SCHEMA_VERSION) return null
        val supported = obj.strictBoolean("supported") ?: return null
        val strippedCount = obj.strictNonNegativeInt("strippedCount") ?: return null
        val truncated = if (obj.containsKey("truncated")) {
            obj.strictBoolean("truncated") ?: return null
        } else {
            false
        }
        val unsupportedReason = if (obj.containsKey("unsupportedReason")) {
            obj.strictString("unsupportedReason") ?: return null
        } else {
            null
        }
        val nodesArray = obj["nodes"] as? JsonArray ?: return null
        val nodes = ArrayList<HtmlPreviewNode>(nodesArray.size)
        for (element in nodesArray) {
            val node = parseStrictHtmlPreviewNode(element) ?: return null
            nodes.add(node)
        }
        return HtmlResultPreview(
            schema = schema,
            supported = supported,
            nodes = nodes,
            strippedCount = strippedCount,
            truncated = truncated,
            unsupportedReason = unsupportedReason,
        )
    }

    private fun parseStrictHtmlPreviewNode(element: JsonElement): HtmlPreviewNode? {
        val obj = element as? JsonObject ?: return null
        return when (obj.strictString("kind")) {
            "heading" -> {
                if (obj.keys != headingNodeKeys) return null
                val level = obj.strictNonNegativeInt("level") ?: return null
                if (level !in 1..6) return null
                val text = obj.strictString("text") ?: return null
                HtmlPreviewNode.Heading(level = level, text = text)
            }
            "paragraph" -> {
                if (obj.keys != textNodeKeys) return null
                HtmlPreviewNode.Paragraph(text = obj.strictString("text") ?: return null)
            }
            "quote" -> {
                if (obj.keys != textNodeKeys) return null
                HtmlPreviewNode.Quote(text = obj.strictString("text") ?: return null)
            }
            "code" -> {
                if (obj.keys != textNodeKeys) return null
                HtmlPreviewNode.Code(text = obj.strictString("text") ?: return null)
            }
            "list" -> {
                if (obj.keys != listNodeKeys) return null
                val ordered = obj.strictBoolean("ordered") ?: return null
                val items = obj.strictStringList("items") ?: return null
                HtmlPreviewNode.ListBlock(ordered = ordered, items = items)
            }
            "table" -> {
                if (!obj.keys.containsAll(tableNodeRequiredKeys)) return null
                if (!tableNodeAllowedKeys.containsAll(obj.keys)) return null
                val caption = if (obj.containsKey("caption")) {
                    obj.strictString("caption") ?: return null
                } else {
                    null
                }
                val headers = obj.strictStringList("headers") ?: return null
                val rowsArray = obj["rows"] as? JsonArray ?: return null
                val rows = ArrayList<List<String>>(rowsArray.size)
                for (rowEl in rowsArray) {
                    val cellsArray = rowEl as? JsonArray ?: return null
                    val cells = cellsArray.strictStrings() ?: return null
                    rows.add(cells)
                }
                HtmlPreviewNode.Table(caption = caption, headers = headers, rows = rows)
            }
            "divider" -> {
                if (obj.keys != dividerNodeKeys) return null
                HtmlPreviewNode.Divider
            }
            else -> null
        }
    }

    private fun JsonObject.strictString(key: String): String? {
        val primitive = this[key] as? JsonPrimitive ?: return null
        return if (primitive.isString) primitive.content else null
    }

    private fun JsonObject.strictBoolean(key: String): Boolean? {
        val primitive = this[key] as? JsonPrimitive ?: return null
        return if (!primitive.isString) primitive.booleanOrNull else null
    }

    private fun JsonObject.strictNonNegativeInt(key: String): Int? {
        val primitive = this[key] as? JsonPrimitive ?: return null
        if (primitive.isString) return null
        if (!nonNegativeIntRegex.matches(primitive.content)) return null
        return primitive.content.toLongOrNull()?.takeIf { it in 0L..Int.MAX_VALUE.toLong() }?.toInt()
    }

    private fun JsonObject.strictStringList(key: String): List<String>? {
        val array = this[key] as? JsonArray ?: return null
        return array.strictStrings()
    }

    private fun JsonArray.strictStrings(): List<String>? {
        val result = ArrayList<String>(size)
        for (element in this) {
            val primitive = element as? JsonPrimitive ?: return null
            if (!primitive.isString) return null
            result.add(primitive.content)
        }
        return result
    }

    fun mapGithub(dto: SessionGithubResponseDto?): SessionGithubLinks {
        val issue = dto?.issue?.takeIf { it.number > 0 }?.let {
            SessionGithubIssueSummary(
                number = it.number,
                url = it.url.trim(),
                title = it.title?.trim().orEmpty(),
            )
        }
        val pr = dto?.pr?.takeIf { it.number > 0 }?.let {
            SessionGithubPrSummary(
                id = it.id.trim(),
                number = it.number,
                title = it.title.trim(),
                url = it.url?.trim().orEmpty(),
                state = it.state.trim(),
                headBranch = it.headBranch.trim(),
                baseBranch = it.baseBranch.trim(),
            )
        }
        return SessionGithubLinks(issue = issue, pr = pr)
    }

    fun mapDiff(dto: DiffResultDto?): SessionDiffSummary? {
        if (dto == null) return null
        val files = dto.files
        if (files.isEmpty()) return SessionDiffSummary()
        return SessionDiffSummary(
            additions = files.sumOf { it.additions.coerceAtLeast(0) },
            deletions = files.sumOf { it.deletions.coerceAtLeast(0) },
            fileCount = files.size,
        )
    }

    fun mapSchedules(dto: SessionSchedulesResponseDto?): SessionSchedulesSnapshot {
        if (dto == null) return SessionSchedulesSnapshot()
        val drafts = dto.drafts.mapNotNull { draft ->
            val id = draft.id.trim()
            if (id.isEmpty()) return@mapNotNull null
            val (cadence, timezone) = describeSchedule(draft.schedule)
            SessionScheduleDraft(
                id = id,
                revision = draft.revision.trim(),
                state = draft.state.trim().ifEmpty { "ready" },
                title = draft.title.trim().ifEmpty { draft.promptMd.trim().lineSequence().firstOrNull().orEmpty().ifEmpty { "예약 초안" } },
                promptMd = draft.promptMd.trim(),
                cadenceSummary = cadence,
                timezone = timezone,
                nextRunsMs = draft.nextRunsMs,
                autonomy = draft.autonomy?.trim().orEmpty(),
            )
        }
        val schedules = dto.schedules.mapNotNull { item ->
            val id = item.id.trim()
            if (id.isEmpty()) return@mapNotNull null
            val (cadence, timezone) = describeSchedule(item.schedule)
            SessionScheduleItem(
                id = id,
                revision = item.revision.trim(),
                state = item.state.trim().ifEmpty { "active" },
                pauseReason = item.pauseReason?.trim()?.takeIf { it.isNotEmpty() },
                title = item.title.trim().ifEmpty { item.promptMd.trim().lineSequence().firstOrNull().orEmpty().ifEmpty { "예약 작업" } },
                promptMd = item.promptMd.trim(),
                cadenceSummary = cadence,
                timezone = timezone,
                autonomy = item.autonomy.trim(),
                nextRunsMs = item.nextRunsMs,
                allowedActions = item.allowedActions.mapNotNull { it.trim().takeIf(String::isNotEmpty) }.toSet(),
            )
        }
        return SessionSchedulesSnapshot(
            revision = dto.revision.trim(),
            automationsEnabled = dto.automationsEnabled,
            canManage = dto.access.canManage,
            accessReason = dto.access.reason?.trim()?.takeIf { it.isNotEmpty() },
            drafts = drafts,
            schedules = schedules,
        )
    }

    private fun describeSchedule(element: JsonElement?): Pair<String, String> {
        val obj = element as? JsonObject ?: return "" to ""
        val kind = (obj["kind"] as? JsonPrimitive)?.content?.trim().orEmpty()
        val tz = (obj["timezone"] as? JsonPrimitive)?.content?.trim().orEmpty()
        val time = (obj["time"] as? JsonPrimitive)?.content?.trim().orEmpty()
        val minutes = (obj["everyMinutes"] as? JsonPrimitive)?.content?.toIntOrNull()
        val hours = (obj["everyHours"] as? JsonPrimitive)?.content?.toIntOrNull()
        val expr = (obj["expr"] as? JsonPrimitive)?.content?.trim()
            ?: (obj["cron"] as? JsonPrimitive)?.content?.trim().orEmpty()
        val label = when (kind.lowercase()) {
            "hourly" -> "매시간"
            "daily" -> if (time.isNotEmpty()) "매일 $time" else "매일"
            "weekly" -> if (time.isNotEmpty()) "매주 $time" else "매주"
            "weekdays" -> if (time.isNotEmpty()) "평일 $time" else "평일"
            "interval" -> when {
                hours != null && hours > 0 -> "${hours}시간마다"
                minutes != null && minutes > 0 -> "${minutes}분마다"
                else -> "반복 실행"
            }
            "once" -> "1회 실행"
            "cron" -> expr.ifEmpty { "예약 주기" }
            else -> when {
                expr.isNotEmpty() -> expr
                time.isNotEmpty() -> time
                else -> ""
            }
        }
        return label to tz
    }

    fun decodeFlow(rawJson: String): SessionFlowSnapshot {
        val dto = runCatching {
            json.decodeFromString(SessionFlowResponseDto.serializer(), rawJson)
        }.getOrNull()
        return mapFlow(dto)
    }

    fun decodeArtifacts(rawJson: String): List<SessionArtifactSummary> {
        val dtos = runCatching {
            json.decodeFromString(ListSerializer(ArtifactResponseDto.serializer()), rawJson)
        }.getOrNull()
        return mapArtifacts(dtos)
    }

    fun decodeGithub(rawJson: String): SessionGithubLinks {
        val dto = runCatching {
            json.decodeFromString(SessionGithubResponseDto.serializer(), rawJson)
        }.getOrNull()
        return mapGithub(dto)
    }
}
