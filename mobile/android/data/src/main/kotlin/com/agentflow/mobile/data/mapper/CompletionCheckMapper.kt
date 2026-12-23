package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.AutomaticReturn
import com.agentflow.mobile.core.model.CompletionCheck
import com.agentflow.mobile.core.model.CompletionCheckFailure
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.core.network.dto.SessionTurnDto
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull

object CompletionCheckMapper {
    const val CAPABILITY = "sessions.completion_checks"
    private const val KIND = "completion_check"

    fun isAvailable(capabilities: CapabilitiesSnapshotDto?): Boolean =
        capabilities?.takeIf { it.schema == 1 }?.items?.get(CAPABILITY)?.state == "available"

    fun automaticTurnIds(items: List<SessionItemDto>, turns: List<SessionTurnDto>): Set<String> {
        val ids = turns.filter { it.kind == KIND }.mapTo(mutableSetOf()) { it.id }
        items.forEach { entry -> checkObject(entry)?.let { ids += autoTurnIds(it) } }
        ids.remove("")
        return ids
    }

    fun isAutomaticMessage(entry: SessionItemDto, automaticTurnIds: Set<String>): Boolean {
        val obj = entry.item as? JsonObject ?: return false
        if (obj["kind"].text() != "user_message") return false
        val origin = (obj["input"] as? JsonObject)?.get("origin").text()
        return origin == KIND || entry.turnId in automaticTurnIds
    }

    fun map(
        sortedItems: List<SessionItemDto>,
        messageIdsByIndex: Map<Int, String>,
        sessionId: String,
    ): ImmutableList<CompletionCheck> {
        val checks = linkedMapOf<String, CompletionCheck>()
        var lastMessageId: String? = null
        sortedItems.forEachIndexed { index, entry ->
            lastMessageId = messageIdsByIndex[index] ?: lastMessageId
            if (entry.sessionId.isNotBlank() && entry.sessionId != sessionId) return@forEachIndexed
            val obj = checkObject(entry) ?: return@forEachIndexed
            val id = obj["id"].text() ?: obj["chainId"].text() ?: "${entry.turnId}-${entry.position}"
            checks[id] = CompletionCheck(
                id = id,
                state = obj["state"].text(),
                status = obj["status"].text(),
                reason = obj["reason"].text(),
                stoppedBy = obj["stoppedBy"].text(),
                stopDetail = obj["stopDetail"].text(),
                returnedCount = (obj["returnedCount"] as? JsonPrimitive)?.intOrNull,
                maxReturns = (obj["maxReturns"] as? JsonPrimitive)?.intOrNull,
                failures = failures(obj),
                autoTurnIds = autoTurnIds(obj).toImmutableList(),
                afterMessageId = lastMessageId,
            )
        }
        return checks.values.toImmutableList()
    }

    fun automaticReturns(
        sortedItems: List<SessionItemDto>,
        messageIdsByIndex: Map<Int, String>,
        automaticTurnIds: Set<String>,
        sessionId: String,
    ): ImmutableList<AutomaticReturn> {
        val orders = sortedItems.mapNotNull(::checkObject).map(::autoTurnIds)
        val returns = linkedMapOf<String, AutomaticReturn>()
        var lastMessageId: String? = null
        sortedItems.forEachIndexed { index, entry ->
            lastMessageId = messageIdsByIndex[index] ?: lastMessageId
            if (entry.sessionId.isNotBlank() && entry.sessionId != sessionId) return@forEachIndexed
            if (!isAutomaticMessage(entry, automaticTurnIds)) return@forEachIndexed
            val id = (entry.item as? JsonObject)?.get("id").text() ?: "${entry.turnId}-${entry.position}"
            val place = orders.map { it.indexOf(entry.turnId) }.lastOrNull { it >= 0 }
            if (id !in returns) returns[id] = AutomaticReturn(id, place?.plus(1), lastMessageId)
        }
        return returns.values.toImmutableList()
    }

    private fun checkObject(entry: SessionItemDto): JsonObject? =
        (entry.item as? JsonObject)?.takeIf { it["kind"].text() == KIND }

    private fun autoTurnIds(obj: JsonObject): List<String> =
        (obj["autoTurnIds"] as? JsonArray).orEmpty().mapNotNull { it.text() }

    private fun failures(obj: JsonObject): ImmutableList<CompletionCheckFailure> =
        (obj["failures"] as? JsonArray).orEmpty().mapNotNull { element ->
            val failure = element as? JsonObject ?: return@mapNotNull null
            CompletionCheckFailure(
                command = failure["command"].text() ?: return@mapNotNull null,
                exitCode = (failure["exitCode"] as? JsonPrimitive)?.intOrNull,
                timedOut = (failure["timedOut"] as? JsonPrimitive)?.booleanOrNull == true,
            )
        }.toImmutableList()

    private fun JsonElement?.text(): String? =
        (this as? JsonPrimitive)?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
}
