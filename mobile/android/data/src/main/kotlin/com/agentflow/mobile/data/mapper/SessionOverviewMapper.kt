package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ArtifactHtmlPreview
import com.agentflow.mobile.core.model.HtmlPreviewNode
import com.agentflow.mobile.core.model.HtmlResultPreview
import com.agentflow.mobile.core.model.SESSION_AGENTS_CAPABILITY_ID
import com.agentflow.mobile.core.model.SESSION_AGENTS_SCHEMA
import com.agentflow.mobile.core.model.SessionAgentCounts
import com.agentflow.mobile.core.model.SessionAgentItem
import com.agentflow.mobile.core.model.SessionAgentKind
import com.agentflow.mobile.core.model.SessionAgentStatus
import com.agentflow.mobile.core.model.SessionAgentTarget
import com.agentflow.mobile.core.model.SessionAgentsObservation
import com.agentflow.mobile.core.model.SessionAgentsPage
import com.agentflow.mobile.core.model.SessionAgentsScope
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
import com.agentflow.mobile.core.model.SessionScheduleDraftQuestion
import com.agentflow.mobile.core.model.SessionScheduleItem
import com.agentflow.mobile.core.model.SessionSchedulesSnapshot
import com.agentflow.mobile.core.network.dto.ArtifactResponseDto
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.DiffResultDto
import com.agentflow.mobile.core.network.dto.SessionAgentCountsDto
import com.agentflow.mobile.core.network.dto.SessionAgentTargetDto
import com.agentflow.mobile.core.network.dto.SessionAgentsResponseDto
import com.agentflow.mobile.core.network.dto.SessionFlowResponseDto
import com.agentflow.mobile.core.network.dto.SessionGithubResponseDto
import com.agentflow.mobile.core.network.dto.SessionSchedulesResponseDto
import java.util.Locale
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull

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

    const val SESSION_SCHEDULES_CAPABILITY = "sessions.schedules"

    fun isSessionSchedulesAvailable(capabilities: CapabilitiesSnapshotDto?): Boolean =
        capabilities?.takeIf { it.schema == 1 }?.items?.get(SESSION_SCHEDULES_CAPABILITY)?.state == "available"

    fun mapSchedules(dto: SessionSchedulesResponseDto?): SessionSchedulesSnapshot {
        if (dto == null) return SessionSchedulesSnapshot()
        val drafts = dto.drafts.mapNotNull { draft ->
            val id = draft.id.trim()
            if (id.isEmpty()) return@mapNotNull null
            val (cadence, timezone) = describeSchedule(draft.schedule)
            val questions = draft.questions.mapNotNull { q ->
                val reason = q.reason.trim()
                if (reason.isEmpty()) return@mapNotNull null
                SessionScheduleDraftQuestion(
                    field = q.field.trim().ifEmpty { "schedule" },
                    reason = reason,
                )
            }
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
                questions = questions,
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

    fun describeSchedule(element: JsonElement?): Pair<String, String> {
        val obj = element as? JsonObject ?: return "" to ""
        val tz = obj.textField("timezone")
        val mode = obj.textField("scheduleMode").lowercase(Locale.ROOT)
        val timeOfDay = obj.textField("timeOfDay")
        val daysOfWeek = parseDaysOfWeek(obj["daysOfWeek"])
        val dayOfMonth = obj.intField("dayOfMonth")?.takeIf { it in 1..31 }
        val intervalMinutes = obj.intField("intervalMinutes")?.takeIf { it > 0 }
        val intervalHours = obj.intField("intervalHours")?.takeIf { it > 0 }
        val cron = obj.textField("cron")
        val label = when (mode) {
            "daily" -> if (timeOfDay.isNotEmpty()) "매일 $timeOfDay" else "매일"
            "weekdays" -> if (timeOfDay.isNotEmpty()) "평일 $timeOfDay" else "평일"
            "weekly" -> {
                val dayText = when {
                    daysOfWeek == listOf(1, 2, 3, 4, 5) -> "평일"
                    daysOfWeek.isNotEmpty() -> "매주 ${formatDaysKo(daysOfWeek)}"
                    else -> "매주"
                }
                if (timeOfDay.isNotEmpty()) "$dayText $timeOfDay" else dayText
            }
            "monthly" -> {
                val base = if (dayOfMonth != null) "매월 ${dayOfMonth}일" else "매월"
                if (timeOfDay.isNotEmpty()) "$base $timeOfDay" else base
            }
            "interval" -> {
                val totalMinutes = (intervalHours ?: 0) * 60 + (intervalMinutes ?: 0)
                when {
                    totalMinutes >= 60 && totalMinutes % 60 == 0 -> "${totalMinutes / 60}시간마다"
                    totalMinutes > 0 -> "${totalMinutes}분마다"
                    else -> "반복 실행"
                }
            }
            "custom" -> describeCustomCron(cron)
            else -> when {
                timeOfDay.isNotEmpty() -> "반복 $timeOfDay"
                cron.isNotEmpty() -> describeCustomCron(cron)
                obj.isNotEmpty() -> "반복 실행"
                else -> ""
            }
        }
        return label to tz
    }

    private fun JsonObject.textField(key: String): String =
        (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull?.trim().orEmpty()

    private fun JsonObject.intField(key: String): Int? =
        (this[key] as? JsonPrimitive)?.let { it.intOrNull ?: it.contentOrNull?.trim()?.toIntOrNull() }

    private fun parseDaysOfWeek(element: JsonElement?): List<Int> {
        val arr = element as? JsonArray ?: return emptyList()
        val parsed = mutableListOf<Int>()
        for (item in arr) {
            val primitive = item as? JsonPrimitive ?: continue
            val token = primitive.contentOrNull?.trim()?.lowercase(Locale.ROOT) ?: continue
            val day = parseDayToken(token) ?: continue
            if (day !in parsed) parsed.add(day)
        }
        parsed.sort()
        return parsed
    }

    private fun parseDayToken(token: String): Int? = when (token) {
        "0", "7", "sun", "sunday", "일" -> 0
        "1", "mon", "monday", "월" -> 1
        "2", "tue", "tues", "tuesday", "화" -> 2
        "3", "wed", "wednesday", "수" -> 3
        "4", "thu", "thur", "thurs", "thursday", "목" -> 4
        "5", "fri", "friday", "금" -> 5
        "6", "sat", "saturday", "토" -> 6
        else -> null
    }

    private fun formatDaysKo(days: List<Int>): String = days.mapNotNull { day ->
        when (day) {
            0 -> "일"
            1 -> "월"
            2 -> "화"
            3 -> "수"
            4 -> "목"
            5 -> "금"
            6 -> "토"
            else -> null
        }
    }.joinToString("·")

    private fun parseCronDayList(field: String): List<Int>? {
        if (field == "*") return emptyList()
        val result = mutableListOf<Int>()
        for (part in field.split(',')) {
            val clean = part.trim()
            if (clean.isEmpty()) return null
            if ('-' in clean) {
                val bounds = clean.split('-')
                if (bounds.size != 2) return null
                val start = parseDayToken(bounds[0].trim().lowercase(Locale.ROOT)) ?: return null
                val end = parseDayToken(bounds[1].trim().lowercase(Locale.ROOT)) ?: return null
                if (start > end) return null
                for (d in start..end) {
                    if (d !in result) result.add(d)
                }
            } else {
                val day = parseDayToken(clean.lowercase(Locale.ROOT)) ?: return null
                if (day !in result) result.add(day)
            }
        }
        result.sort()
        return result
    }

    private fun parseCronDomList(field: String): List<Int>? {
        val result = mutableListOf<Int>()
        for (part in field.split(',')) {
            val clean = part.trim()
            if (clean.isEmpty()) return null
            if ('-' in clean) {
                val bounds = clean.split('-')
                if (bounds.size != 2) return null
                val start = bounds[0].trim().toIntOrNull()?.takeIf { it in 1..31 } ?: return null
                val end = bounds[1].trim().toIntOrNull()?.takeIf { it in 1..31 } ?: return null
                if (start > end) return null
                for (d in start..end) {
                    if (d !in result) result.add(d)
                }
            } else {
                val day = clean.toIntOrNull()?.takeIf { it in 1..31 } ?: return null
                if (day !in result) result.add(day)
            }
        }
        return result.takeIf { it.isNotEmpty() }
    }

    private fun describeCustomCron(cron: String): String {
        val fields = cron.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }
        if (fields.size != 5) return "사용자 지정 반복"
        val (minField, hourField, domField, monthField, dowField) = fields
        val dowPrefix = when (val days = parseCronDayList(dowField)) {
            null -> return "사용자 지정 반복"
            emptyList<Int>() -> ""
            listOf(1, 2, 3, 4, 5) -> "평일 "
            else -> "매주 ${formatDaysKo(days)} "
        }
        if (minField == "0" && hourField == "*" && domField == "*" && monthField == "*") {
            return if (dowPrefix.isEmpty()) "매시간" else "${dowPrefix}매시간"
        }
        if (minField.startsWith("*/") && hourField == "*" && domField == "*" && monthField == "*") {
            val step = minField.removePrefix("*/").toIntOrNull()
            if (step != null && step in 1..30 && 60 % step == 0) {
                return "$dowPrefix${step}분마다"
            }
            return "사용자 지정 반복"
        }
        if (minField == "0" && hourField.startsWith("*/") && domField == "*" && monthField == "*") {
            val step = hourField.removePrefix("*/").toIntOrNull()
            if (step != null && step in 1..12 && 24 % step == 0) {
                return "${dowPrefix}${step}시간마다"
            }
            return "사용자 지정 반복"
        }
        val minute = minField.toIntOrNull()?.takeIf { it in 0..59 }
        val hour = hourField.toIntOrNull()?.takeIf { it in 0..23 }
        if (minute != null && hourField == "*" && domField == "*" && monthField == "*" && dowField == "*") {
            return "매시간 ${minute}분"
        }
        if (minute != null && hour != null) {
            val clock = "%02d:%02d".format(Locale.ROOT, hour, minute)
            if (domField == "*" && monthField == "*") {
                return if (dowPrefix.isEmpty()) "매일 $clock" else "$dowPrefix$clock"
            }
            if (monthField == "*" && dowField == "*") {
                val domDays = parseCronDomList(domField)
                if (domDays != null) {
                    return "매월 ${domDays.joinToString("·")}일 $clock"
                }
            }
            val domSingle = domField.toIntOrNull()?.takeIf { it in 1..31 }
            val monthSingle = monthField.toIntOrNull()?.takeIf { it in 1..12 }
            if (domSingle != null && monthSingle != null && dowField == "*") {
                return "매년 ${monthSingle}월 ${domSingle}일 $clock"
            }
        }
        return "사용자 지정 반복"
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

    fun isSessionAgentsAvailable(capabilities: CapabilitiesSnapshotDto?): Boolean =
        capabilities?.takeIf { it.schema == 1 }
            ?.items?.get(SESSION_AGENTS_CAPABILITY_ID)?.state == "available"

    fun mapSessionAgents(dto: SessionAgentsResponseDto?): SessionAgentsPage {
        if (dto == null) return SessionAgentsPage()
        val observation = SessionAgentsObservation.fromWire(dto.observation)
        val counts = if (observation == SessionAgentsObservation.OBSERVED) {
            dto.counts?.let(::mapAgentCounts)
        } else {
            null
        }
        val taskCounts = dto.taskCounts?.let(::mapAgentCounts)
        val items = dto.items.mapNotNull { item ->
            val key = item.key.trim()
            if (key.isEmpty()) return@mapNotNull null
            val kind = SessionAgentKind.fromWire(item.kind)
            val role = item.role?.trim()?.takeIf { it.isNotEmpty() }
            val resolvedTitle = item.title?.trim()?.takeIf { it.isNotEmpty() }
                ?: role
                ?: kind.labelKo
            SessionAgentItem(
                key = key,
                parentKey = item.parentKey?.trim()?.takeIf { it.isNotEmpty() },
                kind = kind,
                status = SessionAgentStatus.fromWire(item.status),
                title = resolvedTitle,
                role = role,
                provider = item.provider.trim(),
                model = item.model?.trim()?.takeIf { it.isNotEmpty() },
                reason = item.reason?.trim()?.takeIf { it.isNotEmpty() },
                detail = item.detail?.trim()?.takeIf { it.isNotEmpty() },
                attempt = item.attempt?.takeIf { it > 0 },
                startedAt = item.startedAt?.trim()?.takeIf { it.isNotEmpty() },
                endedAt = item.endedAt?.trim()?.takeIf { it.isNotEmpty() },
                unobserved = item.unobserved.map { it.trim() }.filter { it.isNotEmpty() },
                target = mapAgentTarget(item.target),
                accountLabel = item.accountLabel?.trim()?.takeIf { it.isNotEmpty() },
            )
        }
        return SessionAgentsPage(
            schema = dto.schema.trim().ifEmpty { SESSION_AGENTS_SCHEMA },
            sessionId = dto.sessionId.trim(),
            projectId = dto.projectId?.trim()?.takeIf { it.isNotEmpty() },
            scope = SessionAgentsScope.fromWire(dto.scope),
            revision = dto.revision.trim(),
            observation = observation,
            unobserved = dto.unobserved.map { it.trim() }.filter { it.isNotEmpty() },
            counts = counts,
            taskCounts = taskCounts,
            items = items,
            nextCursor = dto.nextCursor?.trim()?.takeIf { it.isNotEmpty() },
        )
    }

    fun decodeSessionAgents(rawJson: String): SessionAgentsPage {
        val dto = runCatching {
            json.decodeFromString(SessionAgentsResponseDto.serializer(), rawJson)
        }.getOrNull()
        return mapSessionAgents(dto)
    }

    private fun mapAgentCounts(dto: SessionAgentCountsDto): SessionAgentCounts = SessionAgentCounts(
        running = dto.running.coerceAtLeast(0),
        waiting = dto.waiting.coerceAtLeast(0),
        blocked = dto.blocked.coerceAtLeast(0),
        done = dto.done.coerceAtLeast(0),
        failed = dto.failed.coerceAtLeast(0),
        cancelled = dto.cancelled.coerceAtLeast(0),
        unconfirmed = dto.unconfirmed.coerceAtLeast(0),
        active = dto.active.coerceAtLeast(0),
        past = dto.past.coerceAtLeast(0),
        total = dto.total.coerceAtLeast(0),
    )

    private fun mapAgentTarget(dto: SessionAgentTargetDto?): SessionAgentTarget? {
        if (dto == null) return null
        val type = dto.type.trim().lowercase(Locale.ROOT)
        val sessionId = dto.sessionId?.trim()?.takeIf { it.isNotEmpty() }
        val runId = dto.runId?.trim()?.takeIf { it.isNotEmpty() }
        val taskId = dto.taskId?.trim()?.takeIf { it.isNotEmpty() }
        val threadId = dto.threadId?.trim()?.takeIf { it.isNotEmpty() }
        val turnId = dto.turnId?.trim()?.takeIf { it.isNotEmpty() }
        val itemId = dto.itemId?.trim()?.takeIf { it.isNotEmpty() }
        return when (type) {
            "session" -> sessionId?.let { SessionAgentTarget.Session(it) }
            "run" -> runId?.let { SessionAgentTarget.Run(it) }
            "task" -> if (sessionId != null && taskId != null) {
                SessionAgentTarget.Task(sessionId = sessionId, taskId = taskId)
            } else {
                null
            }
            "teammate" -> sessionId?.let {
                SessionAgentTarget.Teammate(
                    sessionId = it,
                    threadId = threadId,
                    turnId = turnId,
                    itemId = itemId,
                )
            }
            else -> null
        }
    }
}
