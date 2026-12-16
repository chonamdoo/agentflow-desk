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
        (this as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull } ?: emptyList()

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

    private fun policy(raw: JsonObject?): ReviewPolicyDraft? {
        raw ?: return null
        val slots = raw.arr("slots")?.mapNotNull { element ->
            val o = element as? JsonObject ?: return@mapNotNull null
            val id = o.str("id") ?: return@mapNotNull null
            val primary = candidate(o["primary"]) ?: return@mapNotNull null
            ReviewPolicySlot(id, primary, o.arr("backups")?.mapNotNull(::candidate) ?: emptyList())
        } ?: return null
        return ReviewPolicyDraft(
            revision = raw.str("revision"),
            parallel = raw.bool("parallel") ?: false,
            maxRounds = raw.int("max_rounds") ?: raw.int("maxRounds") ?: 3,
            slots = slots,
        )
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
        return ReviewConfigStatus(
            projectId = raw.str("projectId") ?: fallbackProjectId,
            supportsReviewConfig = raw.bool("supportsReviewConfig") ?: false,
            supportsPolicyConfig = raw.bool("supportsPolicyConfig") ?: false,
            degradedReason = raw.str("degradedReason"),
            floor = raw.str("floor") ?: "cross_provider",
            required = raw.int("required") ?: 2,
            usableCount = raw.int("usableCount") ?: 0,
            runnerMaxParallelCap = raw.int("runnerMaxParallelCap") ?: raw.int("maxParallelCap") ?: 1,
            effectiveMaxParallel = raw.int("effectiveMaxParallel") ?: 1,
            independentProviderCount = raw.int("independentProviderCount") ?: 0,
            minRoundsCap = raw.int("minRoundsCap") ?: 1,
            maxRoundsCap = raw.int("maxRoundsCap") ?: 3,
            revision = raw.str("revision"),
            policy = policy(raw.obj("policy")),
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
        val message = error?.str("message") ?: parsed?.str("message") ?: "HTTP $httpStatus"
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
