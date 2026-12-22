package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ReviewAccountState
import com.agentflow.mobile.core.model.ReviewAttemptSignal
import com.agentflow.mobile.core.model.ReviewCandidate
import com.agentflow.mobile.core.model.ReviewConfigError
import com.agentflow.mobile.core.model.ReviewConfigStatus
import com.agentflow.mobile.core.model.ReviewDeclaredSlot
import com.agentflow.mobile.core.model.ReviewLimitWindow
import com.agentflow.mobile.core.model.ReviewModelOption
import com.agentflow.mobile.core.model.ReviewPolicyDraft
import com.agentflow.mobile.core.model.ReviewPolicyDrafts
import com.agentflow.mobile.core.model.ReviewPolicySlot
import com.agentflow.mobile.core.model.ReviewUnit
import com.agentflow.mobile.core.model.serverErrorMessageKo
import com.agentflow.mobile.core.network.dto.AfRunDto
import com.agentflow.mobile.core.network.dto.RateLimitWindowDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.put

object ReviewConfigMapper {

    private fun JsonObject.obj(key: String): JsonObject? = this[key] as? JsonObject
    private fun JsonObject.arr(key: String): JsonArray? = this[key] as? JsonArray
    private fun JsonObject.str(key: String): String? =
        (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
    private fun JsonObject.bool(key: String): Boolean? = (this[key] as? JsonPrimitive)?.booleanOrNull
    private fun JsonObject.int(key: String): Int? = (this[key] as? JsonPrimitive)?.intOrNull
    private fun JsonElement.strings(): List<String> =
        (this as? JsonArray)?.mapNotNull { element ->
            (element as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
        }?.distinct() ?: emptyList()

    private fun candidate(raw: JsonElement?): ReviewCandidate? {
        val o = raw as? JsonObject ?: return null
        val provider = o.str("provider") ?: return null
        return ReviewCandidate(
            provider = provider,
            accountId = o.str("account_id") ?: o.str("accountId").orEmpty(),
            model = o.str("model"),
            effort = o.str("effort"),
        )
    }

    private fun policy(raw: JsonElement?, issues: MutableList<String>): ReviewPolicyDraft? {
        if (raw == null || raw is JsonNull) return null
        val o = raw as? JsonObject
        val rawSlots = o?.arr("slots")
        val parallel = o?.bool("parallel")
        val rounds = o?.int("max_rounds") ?: o?.int("maxRounds")
        if (o == null || rawSlots == null || parallel == null || rounds == null) {
            issues += "정책 형식을 해석할 수 없습니다"
            return null
        }
        val slots = rawSlots.mapIndexedNotNull { idx, element ->
            val slot = element as? JsonObject
            val id = slot?.str("id")
            val primary = slot?.let { candidate(it["primary"]) }
            val rawBackups = slot?.get("backups")
            val backupArray = rawBackups as? JsonArray
            val backups = backupArray?.mapNotNull(::candidate)
            val backupsValid = rawBackups == null || rawBackups is JsonNull || (backups != null && backups.size == backupArray.size)
            if (id == null || primary == null || !backupsValid) {
                issues += "슬롯 #${idx + 1}을 해석할 수 없습니다"
                null
            } else {
                ReviewPolicySlot(id, primary, backups.orEmpty())
            }
        }
        return ReviewPolicyDraft(revision = o.str("revision"), parallel = parallel, maxRounds = rounds, slots = slots)
    }

    private fun unit(o: JsonObject): ReviewUnit? {
        val provider = o.str("provider") ?: return null
        val ids = o["accountIds"]
        return ReviewUnit(
            provider = provider,
            usable = o.bool("usable") ?: false,
            reason = o.str("reason"),
            disabled = o.bool("disabled") ?: false,
            loggedIn = o.bool("loggedIn"),
            loginExpiresAt = o.str("loginExpiresAt"),
            accountCount = o.int("accountCount") ?: 0,
            accountIds = if (ids == null || ids is JsonNull) null else ids.strings(),
            accountLabels = o["accountLabels"]?.strings() ?: emptyList(),
        )
    }

    private fun models(raw: JsonObject?): Map<String, List<ReviewModelOption>> =
        raw?.mapValues { (_, value) ->
            (value as? JsonArray)?.mapNotNull { element ->
                val o = element as? JsonObject ?: return@mapNotNull null
                val id = o.str("id") ?: return@mapNotNull null
                ReviewModelOption(id, o.str("label"), o["efforts"]?.strings() ?: emptyList(), o.str("defaultEffort"))
            } ?: emptyList()
        } ?: emptyMap()

    fun parseStatus(raw: JsonObject, fallbackProjectId: String): ReviewConfigStatus {
        val declared = raw.obj("declared")
        val issues = mutableListOf<String>()
        fun <T> need(name: String, value: T?): T? = value.also { if (it == null) issues += "$name 값이 없습니다" }
        val parsedPolicy = policy(raw["policy"], issues)
        return ReviewConfigStatus(
            projectId = raw.str("projectId") ?: fallbackProjectId,
            supportsReviewConfig = raw.bool("supportsReviewConfig") ?: false,
            supportsPolicyConfig = raw.bool("supportsPolicyConfig") ?: false,
            degradedReason = raw.str("degradedReason"),
            floor = need("floor", raw.str("floor")),
            required = need("required", raw.int("required")),
            usableCount = need("usableCount", raw.int("usableCount")),
            runnerMaxParallelCap = need("runnerMaxParallelCap", raw.int("runnerMaxParallelCap") ?: raw.int("maxParallelCap")),
            effectiveMaxParallel = need("effectiveMaxParallel", raw.int("effectiveMaxParallel")),
            independentProviderCount = need("independentProviderCount", raw.int("independentProviderCount")),
            minRoundsCap = need("minRoundsCap", raw.int("minRoundsCap")),
            maxRoundsCap = need("maxRoundsCap", raw.int("maxRoundsCap")),
            revision = raw.str("revision"),
            policy = parsedPolicy,
            hasExtendedPolicy = raw.bool("hasExtendedPolicy") ?: false,
            policyParseError = raw.str("policyParseError"),
            stackConflict = raw.bool("stackConflict") ?: false,
            declaredSlots = declared?.arr("slots")?.mapNotNull { element ->
                val o = element as? JsonObject ?: return@mapNotNull null
                val provider = o.str("provider") ?: return@mapNotNull null
                ReviewDeclaredSlot(provider, o.str("model"), o.str("effort"))
            } ?: emptyList(),
            declaredMaxParallel = declared?.int("maxParallel") ?: declared?.int("max_parallel") ?: 1,
            units = raw.arr("units")?.mapNotNull { (it as? JsonObject)?.let(::unit) } ?: emptyList(),
            availableModels = models(raw.obj("availableModels")),
            supportsEffort = raw.obj("supportsEffort")?.mapValues { (_, v) -> (v as? JsonPrimitive)?.booleanOrNull ?: false } ?: emptyMap(),
            parseIssues = issues.toList(),
            kitCapabilities = raw["kitCapabilities"]?.strings() ?: emptyList(),
        )
    }

    private fun candidateJson(candidate: ReviewCandidate) = buildJsonObject {
        put("provider", candidate.provider.trim())
        put("account_id", candidate.accountId.trim())
        candidate.model?.trim()?.takeIf { it.isNotEmpty() }?.let { put("model", it) }
        candidate.effort?.trim()?.takeIf { it.isNotEmpty() }?.let { put("effort", it) }
    }

    fun buildUpdateRequest(projectId: String, draft: ReviewPolicyDraft): JsonObject {
        val revision = draft.revision?.trim()?.takeIf { it.isNotEmpty() }
        val policy = buildJsonObject {
            revision?.let { put("revision", it) }
            put("parallel", draft.parallel)
            put("max_rounds", draft.maxRounds)
            put("slots", buildJsonArray {
                draft.slots.forEach { slot ->
                    add(buildJsonObject {
                        put("id", slot.id.trim())
                        put("primary", candidateJson(slot.primary))
                        put("backups", buildJsonArray { slot.backups.forEach { add(candidateJson(it)) } })
                    })
                }
            })
        }
        return buildJsonObject {
            put("projectId", projectId)
            revision?.let { put("revision", it) }
            put("policy", policy)
        }
    }

    fun parseError(httpStatus: Int, body: String?, json: Json): ReviewConfigError {
        val parsed = body?.let { runCatching { json.parseToJsonElement(it) as? JsonObject }.getOrNull() }
        val error = parsed?.obj("error")
        val code = error?.str("code") ?: parsed?.str("code") ?: "http_$httpStatus"
        val message = serverErrorMessageKo(code, error?.str("message") ?: parsed?.str("message")) ?: "HTTP $httpStatus"
        return ReviewPolicyDrafts.describeError(code, message)
    }

    fun parseAccounts(raw: JsonObject): Pair<List<ReviewAccountState>, List<ReviewLimitWindow>> {
        val accounts = mutableListOf<ReviewAccountState>()
        val windows = mutableListOf<ReviewLimitWindow>()
        raw.arr("accounts")?.forEach { element ->
            val envelope = element as? JsonObject ?: return@forEach
            val account = envelope.obj("account") ?: return@forEach
            val provider = account.str("providerKind") ?: return@forEach
            val status = envelope.obj("status")
            accounts += ReviewAccountState(
                id = account.str("id") ?: envelope.str("id").orEmpty(),
                provider = provider,
                enabled = account.bool("enabled") ?: true,
                archived = account.str("archivedAt") != null,
                authState = status?.str("authState"),
            )
            status?.obj("quotaSnapshot")?.arr("windows")?.forEach { w ->
                (w as? JsonObject)?.let { window(it, provider) }?.let(windows::add)
            }
        }
        return accounts to windows
    }

    private fun window(o: JsonObject, provider: String): ReviewLimitWindow? {
        val id = o.str("windowId") ?: return null
        return ReviewLimitWindow(
            provider = o.str("provider") ?: provider,
            windowId = id,
            status = o.str("status") ?: "ok",
            usedPercent = (o["usedPercent"] as? JsonPrimitive)?.doubleOrNull,
            resetsAt = o.str("resetsAt"),
            stale = o.bool("stale") ?: false,
        )
    }

    fun mapWindows(windows: List<RateLimitWindowDto>): List<ReviewLimitWindow> = windows.mapNotNull { dto ->
        dto.windowId.trim().takeIf { it.isNotEmpty() }?.let {
            ReviewLimitWindow(dto.provider, it, dto.status, dto.usedPercent, dto.resetsAt?.trim()?.takeIf { r -> r.isNotEmpty() }, dto.stale)
        }
    }

    fun attemptsByProject(snapshot: SnapshotResponseDto): Map<String, List<ReviewAttemptSignal>> {
        val af = snapshot.af ?: return emptyMap()
        val runs = af.projects.flatMap { project -> project.runs.map { (it.project ?: project.id) to it } } +
            af.runs.mapNotNull { run -> run.project?.let { it to run } }
        return runs.groupBy({ it.first }, { signals(it.second) }).mapValues { (_, lists) -> lists.flatten().distinct() }
    }

    private fun signals(run: AfRunDto): List<ReviewAttemptSignal> = run.review?.slots.orEmpty().map { slot ->
        ReviewAttemptSignal(slot.provider?.takeIf { it.isNotBlank() } ?: slot.reviewer, slot.status, slot.verdict)
    }
}
