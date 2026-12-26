package com.agentflow.mobile.core.network.dto

import com.agentflow.mobile.core.network.interceptor.HostBinding
import java.time.Instant
import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull

@Serializable
data class HostResourcesSnapshotDto(
    val hostName: String? = null,
    val cpuCores: Int = 0,
    val loadAvg1m: Double? = null,
    val cpuBusyRatio: Double? = null,
    val overloaded: Boolean = false,
    val pressureKind: String? = null,
    val memoryTotalBytes: Long? = null,
    val memoryUsedBytes: Long? = null,
    val diskTotalBytes: Long? = null,
    val diskFreeBytes: Long? = null,
    val diskLow: Boolean = false,
    val waitingTasksCount: Int = 0,
    val sampledAt: String = "",
)

@Serializable
data class HostLocalServerDto(
    val port: Int,
    val host: String,
    val url: String,
    val label: String = "",
    val source: String,
    val projectId: String? = null,
)

@Serializable
data class HostResourcesChangedPayloadDto(
    val hostResources: HostResourcesSnapshotDto,
    val servers: List<HostLocalServerDto>? = null,
)

data class HostResourcesChangedEvent(
    val hostResources: HostResourcesSnapshotDto,
    val servers: List<HostLocalServerDto>?,
    val timestampEpochMs: Long,
)

data class TaggedHostResourcesEvent(
    val baseUrl: String,
    val binding: HostBinding?,
    val event: HostResourcesChangedEvent,
)

data class TaggedHostReconnectEvent(
    val baseUrl: String,
    val binding: HostBinding?,
)

object HostResourcesRealtimeParser {
    const val EVENT_TYPE: String = "host.resources.changed"

    private val json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    }

    fun parseFrames(
        rawJson: String,
        fallbackNowMs: Long = System.currentTimeMillis(),
    ): List<HostResourcesChangedEvent> {
        val root = runCatching { json.parseToJsonElement(rawJson).jsonObject }.getOrNull()
            ?: return emptyList()
        val frameType = root.optionalString("type") ?: return emptyList()
        if (frameType == "events") {
            val array = root["events"] as? JsonArray ?: return emptyList()
            return array.mapNotNull { elem ->
                (elem as? JsonObject)?.let { parseSingleEvent(it, fallbackNowMs) }
            }
        }
        return listOfNotNull(parseSingleEvent(root, fallbackNowMs))
    }

    private fun parseSingleEvent(
        obj: JsonObject,
        fallbackNowMs: Long,
    ): HostResourcesChangedEvent? {
        if (obj.optionalString("type") != EVENT_TYPE) return null
        val payload = (obj["payload"] as? JsonObject) ?: obj
        val resourcesObj = payload["hostResources"] as? JsonObject ?: return null
        val snapshot = runCatching {
            json.decodeFromJsonElement(HostResourcesSnapshotDto.serializer(), resourcesObj)
        }.getOrNull() ?: return null
        val serversElem = payload["servers"]
        val servers = when (serversElem) {
            is JsonArray -> runCatching {
                json.decodeFromJsonElement(ListSerializer(HostLocalServerDto.serializer()), serversElem)
            }.getOrNull()
            else -> null
        }
        val timestampMs = parseTimestampMs(obj, payload) ?: fallbackNowMs
        return HostResourcesChangedEvent(
            hostResources = snapshot,
            servers = servers,
            timestampEpochMs = timestampMs,
        )
    }

    private fun parseTimestampMs(envelope: JsonObject, payload: JsonObject): Long? {
        for (source in listOf(envelope, payload)) {
            for (key in listOf("ts", "timestamp", "at", "createdAt")) {
                val prim = source[key]?.takeIf { it !is JsonNull }?.jsonPrimitive ?: continue
                prim.longOrNull?.let { raw ->
                    return if (raw in 1..99_999_999_999L) raw * 1000L else raw
                }
                val iso = prim.contentOrNull ?: continue
                runCatching { Instant.parse(iso).toEpochMilli() }.getOrNull()?.let { return it }
            }
        }
        return null
    }

    private fun JsonObject.optionalString(key: String): String? =
        this[key]?.takeIf { it !is JsonNull }?.jsonPrimitive?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
}
