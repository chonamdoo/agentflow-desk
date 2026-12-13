package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.IncidentDraftRow
import com.agentflow.mobile.core.model.IncidentOverview
import com.agentflow.mobile.core.model.IncidentVisibility
import com.agentflow.mobile.core.network.dto.IncidentsOverviewDto
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull

internal object IncidentOverviewParser {

    private data class RawIncidentRecord(
        val id: String,
        val visibility: IncidentVisibility,
        val contractId: String? = null,
        val reasonCode: String? = null,
        val title: String? = null,
        val summary: String? = null,
        val ownerRepo: String? = null,
        val occurrenceCount: Int? = null,
        val status: String? = null,
        val linkedIssue: String? = null,
    ) {
        fun mergeMissingFrom(fallback: RawIncidentRecord): RawIncidentRecord = RawIncidentRecord(
            id = id,
            visibility = if (visibility == IncidentVisibility.PRIVATE || fallback.visibility == IncidentVisibility.PRIVATE) {
                IncidentVisibility.PRIVATE
            } else {
                IncidentVisibility.SHAREABLE
            },
            contractId = contractId ?: fallback.contractId,
            reasonCode = reasonCode ?: fallback.reasonCode,
            title = title ?: fallback.title,
            summary = summary ?: fallback.summary,
            ownerRepo = ownerRepo ?: fallback.ownerRepo,
            occurrenceCount = occurrenceCount ?: fallback.occurrenceCount,
            status = status ?: fallback.status,
            linkedIssue = linkedIssue ?: fallback.linkedIssue,
        )
    }

    fun parse(dto: IncidentsOverviewDto): IncidentOverview {
        val hasPrimaryContainer =
            dto.drafts.isPresentContainer() ||
                dto.incidents.isPresentContainer() ||
                dto.privateDrafts.isPresentContainer()
        require(hasPrimaryContainer) { "초안 목록 컨테이너 누락" }

        val privateRecords = linkedMapOf<String, RawIncidentRecord>()
        val shareableRecords = linkedMapOf<String, RawIncidentRecord>()

        fun collect(entry: JsonElement, mapKey: String? = null, forcePrivate: Boolean = false) {
            require(entry is JsonObject) { "초안 항목 형식 오류" }
            val raw = extractRawRecord(entry, mapKey, forcePrivate)
            val bucket = when (raw.visibility) {
                IncidentVisibility.PRIVATE -> privateRecords
                IncidentVisibility.SHAREABLE -> shareableRecords
            }
            bucket[raw.id] = bucket[raw.id]?.mergeMissingFrom(raw) ?: raw
        }

        collectContainer(dto.privateDrafts, allowObjectMap = true, forcePrivate = true, ::collect)
        collectContainer(dto.drafts, allowObjectMap = true, forcePrivate = false, ::collect)
        collectContainer(dto.incidents, allowObjectMap = false, forcePrivate = false, ::collect)

        val privateRows = privateRecords.values.map { privateRaw ->
            val shareableFallback = shareableRecords.remove(privateRaw.id)
            renderRow(primary = privateRaw, fallback = shareableFallback)
        }
        val shareableRows = shareableRecords.values.map { shareableRaw ->
            renderRow(primary = shareableRaw, fallback = null)
        }

        return IncidentOverview(
            shareable = shareableRows,
            privateDrafts = privateRows,
            unobservedCount = optionalArraySize(dto.unobserved),
            envOnlyCount = optionalArraySize(dto.envOnly),
            publishSupported = optionalBoolean(dto.publishSupported) ?: false,
        )
    }

    private fun JsonElement?.isPresentContainer(): Boolean = this != null && this !is JsonNull

    private fun collectContainer(
        element: JsonElement?,
        allowObjectMap: Boolean,
        forcePrivate: Boolean,
        onRecord: (JsonElement, String?, Boolean) -> Unit,
    ) {
        when (element) {
            null, JsonNull -> Unit
            is JsonArray -> element.forEach { onRecord(it, null, forcePrivate) }
            is JsonObject if allowObjectMap -> element.forEach { (key, value) -> onRecord(value, key, forcePrivate) }
            else -> throw IllegalArgumentException("초안 목록 형식 오류")
        }
    }

    private fun optionalArraySize(element: JsonElement?): Int = when (element) {
        null, JsonNull -> 0
        is JsonArray -> element.size
        else -> throw IllegalArgumentException("보조 집계 목록 형식 오류")
    }

    private fun optionalBoolean(element: JsonElement?): Boolean? = when (element) {
        null, JsonNull -> null
        is JsonPrimitive if !element.isString && element.booleanOrNull != null -> element.booleanOrNull
        else -> throw IllegalArgumentException("불리언 필드 형식 오류")
    }

    private fun extractRawRecord(
        record: JsonObject,
        mapKey: String?,
        forcePrivate: Boolean,
    ): RawIncidentRecord {
        val nested = record.nestedDataObject()
        val id = resolveIdentity(record, nested, mapKey)
        val recordRestricted = record.isRestrictedObject()
        val nestedRestricted = nested?.isRestrictedObject() == true
        val visibility = if (forcePrivate || recordRestricted || nestedRestricted) {
            IncidentVisibility.PRIVATE
        } else {
            IncidentVisibility.SHAREABLE
        }
        return RawIncidentRecord(
            id = id,
            visibility = visibility,
            contractId = optionalText(record, nested, "contract_id", "contractId"),
            reasonCode = optionalText(record, nested, "reason_code", "reasonCode"),
            title = optionalText(record, nested, "title"),
            summary = optionalText(record, nested, "summary"),
            ownerRepo = optionalText(record, nested, "owner_repo", "ownerRepo"),
            occurrenceCount = optionalNonNegativeInt(record, nested, "unique_occurrence_count", "uniqueOccurrenceCount"),
            status = optionalText(record, nested, "status"),
            linkedIssue = optionalText(record, nested, "linked_issue", "linkedIssue"),
        )
    }

    private fun JsonObject.nestedDataObject(): JsonObject? {
        val raw = this["data"] ?: return null
        if (raw is JsonNull) return null
        require(raw is JsonObject) { "중첩 data 형식 오류" }
        return raw
    }

    private fun resolveIdentity(
        record: JsonObject,
        nested: JsonObject?,
        mapKey: String?,
    ): String {
        var resolved: String? = null
        fun accept(candidate: String?) {
            if (candidate == null) return
            val normalized = candidate.trim()
            require(normalized.isNotEmpty()) { "초안 식별자 공백 오류" }
            require(resolved == null || resolved == normalized) { "초안 식별자 불일치" }
            resolved = normalized
        }
        accept(mapKey)
        fun inspect(obj: JsonObject) {
            for (field in IDENTITY_FIELDS) {
                val value = obj[field] ?: continue
                if (value is JsonNull) continue
                require(value is JsonPrimitive && value.isString) { "초안 식별자 형식 오류" }
                accept(value.content)
            }
        }
        inspect(record)
        nested?.let(::inspect)
        return requireNotNull(resolved) { "초안 식별자 누락" }
    }

    private fun JsonObject.isRestrictedObject(): Boolean {
        var restricted = false
        if ("visibility" in this) {
            val raw = this["visibility"]
            if (raw == null || raw is JsonNull) {
                restricted = true
            } else {
                require(raw is JsonPrimitive && raw.isString) { "공개 범위 형식 오류" }
                if (raw.content.trim() != "shareable") restricted = true
            }
        }
        for (field in PRIVATE_FLAG_FIELDS) {
            if (field !in this) continue
            val raw = this[field]
            if (raw == null || raw is JsonNull) {
                restricted = true
            } else {
                require(raw is JsonPrimitive && !raw.isString && raw.booleanOrNull != null) { "비공개 플래그 형식 오류" }
                if (raw.booleanOrNull == true) restricted = true
            }
        }
        return restricted
    }

    private fun optionalText(
        record: JsonObject,
        nested: JsonObject?,
        primaryKey: String,
        aliasKey: String? = null,
    ): String? {
        val topPrimary = record.optionalStringField(primaryKey)
        val topAlias = aliasKey?.let { record.optionalStringField(it) }
        val nestedPrimary = nested?.optionalStringField(primaryKey)
        val nestedAlias = aliasKey?.let { nested?.optionalStringField(it) }
        return topPrimary ?: topAlias ?: nestedPrimary ?: nestedAlias
    }

    private fun JsonObject.optionalStringField(name: String): String? {
        val raw = this[name] ?: return null
        if (raw is JsonNull) return null
        require(raw is JsonPrimitive && raw.isString) { "문자열 필드 형식 오류" }
        return raw.content.trim().takeIf { it.isNotEmpty() }
    }

    private fun optionalNonNegativeInt(
        record: JsonObject,
        nested: JsonObject?,
        primaryKey: String,
        aliasKey: String,
    ): Int? {
        val topPrimary = record.optionalNonNegativeIntField(primaryKey)
        val topAlias = record.optionalNonNegativeIntField(aliasKey)
        val nestedPrimary = nested?.optionalNonNegativeIntField(primaryKey)
        val nestedAlias = nested?.optionalNonNegativeIntField(aliasKey)
        return topPrimary ?: topAlias ?: nestedPrimary ?: nestedAlias
    }

    private fun JsonObject.optionalNonNegativeIntField(name: String): Int? {
        val raw = this[name] ?: return null
        if (raw is JsonNull) return null
        require(raw is JsonPrimitive && !raw.isString) { "정수 필드 형식 오류" }
        val parsed = raw.content.toIntOrNull()
        require(parsed != null && parsed >= 0) { "정수 필드 범위 오류" }
        return parsed
    }

    private fun renderRow(
        primary: RawIncidentRecord,
        fallback: RawIncidentRecord?,
    ): IncidentDraftRow {
        val merged = if (fallback != null) primary.mergeMissingFrom(fallback) else primary
        val explicitReason = primary.reasonCode ?: fallback?.reasonCode
        val displayReason = explicitReason
            ?: primary.title
            ?: primary.summary
            ?: fallback?.title
            ?: fallback?.summary
            ?: ""
        val ownerLabel = when (merged.ownerRepo) {
            "core" -> "agentflow-core"
            "desk" -> "agentflow-desk"
            "both" -> "agentflow-core · desk"
            else -> merged.ownerRepo.orEmpty()
        }
        val statusLabel = when {
            merged.linkedIssue != null -> "이슈 연결"
            merged.status == "confirmed" -> "확인됨"
            merged.status == "investigating" -> "조사 중"
            else -> "미분류"
        }
        return IncidentDraftRow(
            draftId = merged.id,
            contractId = merged.contractId.orEmpty(),
            reasonCode = displayReason,
            ownerRepoLabel = ownerLabel,
            occurrenceCount = merged.occurrenceCount,
            statusLabel = statusLabel,
            linkedIssue = merged.linkedIssue,
            isPrivate = merged.visibility == IncidentVisibility.PRIVATE,
            visibility = merged.visibility,
            explicitReasonCode = explicitReason,
            title = merged.title,
            summary = merged.summary,
        )
    }

    private val IDENTITY_FIELDS = listOf("id", "draft_id", "draftId")
    private val PRIVATE_FLAG_FIELDS = listOf("private", "is_private", "isPrivate")
}
