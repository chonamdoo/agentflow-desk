package com.agentflow.mobile.core.agui

import com.agentflow.mobile.core.model.A2UiRawJson
import com.agentflow.mobile.core.model.A2UiRawJson.GenUiEnvelope
import com.agentflow.mobile.core.model.A2UiRawJson.GenUiFrame
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import java.time.Instant
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull

open class AgUiParseException(message: String) : IllegalArgumentException(message)

class AgUiAmbiguousGenUiException : AgUiParseException(UNTRUSTED_FRAME_MESSAGE)

private const val UNTRUSTED_FRAME_MESSAGE = "Untrusted AG-UI genui frame"

object AgUiEventParser {
    private val json = Json { ignoreUnknownKeys = true }

    fun parse(rawJson: String, streamBotId: String? = null): AgUiEvent =
        when (val frame = A2UiRawJson.classifyFrame(rawJson)) {
            GenUiFrame.Ordinary -> decode(parseRoot(rawJson)).also { if (isGenUiEvent(it)) throw AgUiAmbiguousGenUiException() }
            GenUiFrame.Untrusted -> throw AgUiAmbiguousGenUiException()
            is GenUiFrame.Routed -> routedEvent(rawJson, frame, streamBotId)
        }

    private fun routedEvent(rawJson: String, frame: GenUiFrame.Routed, streamBotId: String?): AgUiEvent {
        if (frame.botId != null && streamBotId != null && frame.botId != streamBotId) {
            throw AgUiParseException(UNTRUSTED_FRAME_MESSAGE)
        }
        val owner = frame.resolveOwner(streamBotId)
        if (streamBotId != null && owner == A2UiRawJson.GenUiOwner.Unreadable) throw AgUiAmbiguousGenUiException()
        val botId = frame.botId ?: streamBotId
        val timestamp = frame.timestamp ?: System.currentTimeMillis()
        val event = when (frame.envelope) {
            GenUiEnvelope.VALID -> runCatching { decode(parseRoot(rawJson), timestamp) }.getOrNull()
            GenUiEnvelope.INVALID_PAYLOAD, GenUiEnvelope.MALFORMED -> null
        }
        return when (event) {
            is AgUiEvent.ActivitySnapshot -> event.copy(botId = botId)
            is AgUiEvent.ActivityDelta -> event.copy(botId = botId)
            else -> AgUiEvent.GenUiRejected(
                messageId = frame.messageId,
                activityType = frame.activityType,
                owner = owner,
                isTrustedSnapshot = frame.isFullSnapshot && frame.envelope != GenUiEnvelope.MALFORMED,
                timestamp = timestamp,
            )
        }
    }

    private fun parseRoot(rawJson: String): JsonObject =
        runCatching { json.parseToJsonElement(rawJson).jsonObject }.getOrElse {
            throw AgUiParseException("Malformed AG-UI JSON frame")
        }

    private fun isGenUiEvent(event: AgUiEvent): Boolean = when (event) {
        is AgUiEvent.ActivitySnapshot -> A2UiRawJson.isGenUiActivity(event.activityType)
        is AgUiEvent.ActivityDelta -> A2UiRawJson.isGenUiActivity(event.activityType)
        else -> false
    }

    private fun decode(root: JsonObject, verifiedTimestamp: Long? = null): AgUiEvent {
        val type = root.requiredString("type")
        val isProgressType = type == EVENT_AGENT_TURN_PROGRESS ||
            type == EVENT_BOT_CHAT_PROGRESS ||
            type == EVENT_ROOM_PROGRESS
        val isBotRunEvent = root.containsKey("runRowId") && (type.startsWith("bot.") || type.startsWith("deliverable."))
        val timestamp = verifiedTimestamp ?: when {
            isBotRunEvent || type.startsWith("bot.browser.") -> root.flexibleTimestamp()
            isProgressType -> root.flexibleTimestampOrNull() ?: System.currentTimeMillis()
            (type == "STATE_SNAPSHOT" || type == "CUSTOM") && !root.containsKey("timestamp") -> System.currentTimeMillis()
            else -> root.requiredLong("timestamp")
        }

        return when (type) {
            "RUN_STARTED" -> AgUiEvent.RunStarted(
                threadId = root.requiredString("threadId"),
                runId = root.requiredString("runId"),
                timestamp = timestamp,
            )

            "RUN_FINISHED" -> AgUiEvent.RunFinished(
                threadId = root.requiredString("threadId"),
                runId = root.requiredString("runId"),
                outcome = when (root.requiredString("outcome")) {
                    "success" -> AgUiRunOutcome.SUCCESS
                    "interrupt" -> AgUiRunOutcome.INTERRUPT
                    else -> throw AgUiParseException("Unknown RUN_FINISHED outcome")
                },
                interrupt = root["interrupt"]?.takeIf { it !is JsonNull }?.let(::parseInterrupt),
                result = root["result"],
                timestamp = timestamp,
            )

            "RUN_ERROR" -> AgUiEvent.RunError(
                threadId = root.requiredString("threadId"),
                runId = root.requiredString("runId"),
                message = root.requiredString("message"),
                code = root.optionalString("code"),
                timestamp = timestamp,
            )

            "STEP_STARTED" -> AgUiEvent.StepStarted(
                threadId = root.requiredString("threadId"),
                runId = root.requiredString("runId"),
                stepName = root.requiredString("stepName"),
                timestamp = timestamp,
            )

            "STEP_FINISHED" -> AgUiEvent.StepFinished(
                threadId = root.requiredString("threadId"),
                runId = root.requiredString("runId"),
                stepName = root.requiredString("stepName"),
                timestamp = timestamp,
            )

            "TEXT_MESSAGE_START" -> AgUiEvent.TextMessageStart(
                messageId = root.requiredString("messageId"),
                role = parseRole(root.optionalString("role") ?: "assistant"),
                timestamp = timestamp,
            )

            "TEXT_MESSAGE_CONTENT" -> AgUiEvent.TextMessageContent(
                messageId = root.requiredString("messageId"),
                delta = root.requiredAllowEmptyString("delta"),
                timestamp = timestamp,
            )

            "TEXT_MESSAGE_END" -> AgUiEvent.TextMessageEnd(
                messageId = root.requiredString("messageId"),
                timestamp = timestamp,
            )

            "TOOL_CALL_START" -> AgUiEvent.ToolCallStart(
                toolCallId = root.requiredString("toolCallId"),
                toolCallName = root.requiredString("toolCallName"),
                parentMessageId = root.optionalString("parentMessageId"),
                timestamp = timestamp,
            )

            "TOOL_CALL_ARGS" -> AgUiEvent.ToolCallArgs(
                toolCallId = root.requiredString("toolCallId"),
                delta = root.requiredAllowEmptyString("delta"),
                timestamp = timestamp,
            )

            "TOOL_CALL_END" -> AgUiEvent.ToolCallEnd(
                toolCallId = root.requiredString("toolCallId"),
                timestamp = timestamp,
            )

            "TOOL_CALL_RESULT" -> AgUiEvent.ToolCallResult(
                messageId = root.requiredString("messageId"),
                toolCallId = root.requiredString("toolCallId"),
                content = root.requiredAllowEmptyString("content"),
                role = root.optionalString("role")?.let(::parseRole) ?: AgUiRole.TOOL,
                timestamp = timestamp,
            )

            "STATE_SNAPSHOT" -> AgUiEvent.StateSnapshot(
                snapshot = root["snapshot"]?.jsonObject
                    ?: throw AgUiParseException("STATE_SNAPSHOT requires object snapshot"),
                timestamp = timestamp,
            )

            "STATE_DELTA" -> AgUiEvent.StateDelta(
                delta = parsePatchOps(
                    root["delta"]?.jsonArray
                        ?: throw AgUiParseException("STATE_DELTA requires array delta"),
                ),
                timestamp = timestamp,
            )

            "ACTIVITY_SNAPSHOT" -> AgUiEvent.ActivitySnapshot(
                messageId = root.requiredString("messageId"),
                activityType = root.requiredString("activityType"),
                content = root["content"]?.jsonObject
                    ?: throw AgUiParseException("ACTIVITY_SNAPSHOT requires object content"),
                replace = root["replace"]?.jsonPrimitive?.booleanOrNull ?: true,
                timestamp = timestamp,
            )

            "ACTIVITY_DELTA" -> AgUiEvent.ActivityDelta(
                messageId = root.requiredString("messageId"),
                activityType = root.requiredString("activityType"),
                patch = parsePatchOps(
                    root["patch"]?.jsonArray
                        ?: throw AgUiParseException("ACTIVITY_DELTA requires array patch"),
                ),
                timestamp = timestamp,
            )

            "CUSTOM" -> AgUiEvent.Custom(
                name = root.requiredString("name"),
                value = root["value"] ?: JsonNull,
                timestamp = timestamp,
            )

            BotBrowserEventMapper.EVENT_STEP -> BotBrowserEventMapper.parseStep(
                obj = (root["payload"] as? JsonObject) ?: root,
                fallbackTimestamp = timestamp,
            )

            BotBrowserEventMapper.EVENT_SCREENSHOT -> BotBrowserEventMapper.parseScreenshot(
                obj = (root["payload"] as? JsonObject) ?: root,
                fallbackTimestamp = timestamp,
            )

            BotBrowserEventMapper.EVENT_WALL -> BotBrowserEventMapper.parseWall(
                obj = (root["payload"] as? JsonObject) ?: root,
                fallbackTimestamp = timestamp,
            )

            BotBrowserEventMapper.EVENT_WALL_RESOLVED -> BotBrowserEventMapper.parseWallResolved(
                obj = (root["payload"] as? JsonObject) ?: root,
                fallbackTimestamp = timestamp,
            )

            EVENT_AGENT_TURN_PROGRESS -> parseTurnProgress(
                obj = (root["payload"] as? JsonObject) ?: root,
                fallbackSessionId = root.optionalString("sessionId"),
                timestamp = timestamp,
            )

            EVENT_BOT_CHAT_PROGRESS -> parseBotChatProgress(
                obj = (root["payload"] as? JsonObject) ?: root,
                timestamp = timestamp,
            )

            EVENT_ROOM_PROGRESS -> parseRoomProgress(
                obj = (root["payload"] as? JsonObject) ?: root,
                timestamp = timestamp,
            )

            else -> if (isBotRunEvent) {
                AgUiEvent.Custom(type, root.getValue("payload"), timestamp)
            } else {
                throw AgUiParseException("Unsupported AG-UI event type: $type")
            }
        }
    }

    fun parseChatTerminal(payload: JsonObject, timestamp: Long): DeskRealtimeEvent.BotChatMessageTerminal? {
        val botId = payload.optionalString("botId") ?: return null
        val messageId = payload.optionalString("messageId") ?: return null
        val phase = BotMessagePhase.fromWire(payload.optionalString("phase"))
        val isFinal = payload["isFinal"]?.takeIf { it !is JsonNull }?.jsonPrimitive?.booleanOrNull
        return DeskRealtimeEvent.BotChatMessageTerminal(
            botId = botId,
            conversationId = payload.optionalString("conversationId").orEmpty(),
            messageId = messageId,
            phase = phase,
            timestampEpochMs = timestamp,
            contentRevision = payload["contentRevision"]?.takeIf { it !is JsonNull }?.jsonPrimitive?.longOrNull,
            isFinal = isFinal,
        )
    }

    internal fun parseTurnProgress(
        obj: JsonObject,
        fallbackSessionId: String? = null,
        timestamp: Long,
    ): AgUiEvent.TurnProgress = AgUiEvent.TurnProgress(
        sessionId = obj.optionalString("sessionId") ?: fallbackSessionId.orEmpty(),
        turnId = obj.optionalString("turnId").orEmpty(),
        label = obj.optionalString("label").orEmpty(),
        phase = obj.optionalString("phase").orEmpty(),
        heartbeat = obj["heartbeat"]?.jsonPrimitive?.booleanOrNull ?: true,
        hasOutput = obj["hasOutput"]?.jsonPrimitive?.booleanOrNull ?: false,
        timestamp = timestamp,
    )

    fun parseBotChatProgress(
        obj: JsonObject,
        timestamp: Long,
    ): AgUiEvent.BotChatProgress = AgUiEvent.BotChatProgress(
        botId = obj.optionalString("botId").orEmpty(),
        conversationId = obj.optionalString("conversationId").orEmpty(),
        messageId = obj.optionalString("messageId").orEmpty(),
        phase = obj.optionalString("phase").orEmpty(),
        label = obj.optionalString("label").orEmpty(),
        heartbeat = obj["heartbeat"]?.jsonPrimitive?.booleanOrNull ?: true,
        hasOutput = obj["hasOutput"]?.jsonPrimitive?.booleanOrNull ?: false,
        timestamp = timestamp,
    )

    internal fun parseRoomProgress(
        obj: JsonObject,
        timestamp: Long,
    ): AgUiEvent.RoomProgress = AgUiEvent.RoomProgress(
        roomId = obj.optionalString("roomId").orEmpty(),
        chainId = obj.optionalString("chainId"),
        botId = obj.optionalString("botId").orEmpty(),
        displayName = obj.optionalString("displayName") ?: obj.optionalString("botId").orEmpty(),
        provider = obj.optionalString("provider"),
        model = obj.optionalString("model"),
        hop = obj["hop"]?.jsonPrimitive?.intOrNull ?: 0,
        maxHops = obj["maxHops"]?.jsonPrimitive?.intOrNull ?: 0,
        phase = obj.optionalString("phase").orEmpty(),
        label = obj.optionalString("label").orEmpty(),
        heartbeat = obj["heartbeat"]?.jsonPrimitive?.booleanOrNull ?: true,
        hasOutput = obj["hasOutput"]?.jsonPrimitive?.booleanOrNull ?: false,
        timestamp = timestamp,
    )

    const val EVENT_AGENT_TURN_PROGRESS: String = "agent.turn.progress"
    const val EVENT_BOT_CHAT_PROGRESS: String = "bot.chat.progress"
    const val EVENT_ROOM_PROGRESS: String = "room.progress"

    private fun parseInterrupt(element: JsonElement): AgUiInterrupt {
        val obj = element.jsonObject
        return AgUiInterrupt(
            id = obj.requiredString("id"),
            reason = obj.requiredString("reason"),
            payload = obj["payload"]?.takeIf { it !is JsonNull }?.jsonObject,
        )
    }

    private fun parsePatchOps(array: JsonArray): List<JsonPatchOp> =
        array.map { element ->
            val obj = element.jsonObject
            val path = obj.requiredAllowEmptyString("path")
            when (val op = obj.requiredString("op")) {
                "add" -> JsonPatchOp.Add(
                    path = path,
                    value = obj["value"] ?: JsonNull,
                )
                "replace" -> JsonPatchOp.Replace(
                    path = path,
                    value = obj["value"] ?: JsonNull,
                )
                "remove" -> JsonPatchOp.Remove(path = path)
                else -> throw AgUiParseException("Unsupported JSON Patch op: $op")
            }
        }

    private fun parseRole(raw: String): AgUiRole =
        when (raw.lowercase()) {
            "developer" -> AgUiRole.DEVELOPER
            "system" -> AgUiRole.SYSTEM
            "assistant" -> AgUiRole.ASSISTANT
            "user" -> AgUiRole.USER
            "tool" -> AgUiRole.TOOL
            else -> throw AgUiParseException("Unsupported AG-UI role: $raw")
        }

    private fun JsonObject.requiredString(key: String): String {
        val value = this[key]?.jsonPrimitive?.contentOrNull
        if (value.isNullOrEmpty()) {
            throw AgUiParseException("Missing required field: $key")
        }
        return value
    }

    private fun JsonObject.requiredAllowEmptyString(key: String): String =
        this[key]?.jsonPrimitive?.contentOrNull
            ?: throw AgUiParseException("Missing required string field: $key")

    private fun JsonObject.optionalString(key: String): String? =
        (this[key] as? JsonPrimitive)?.contentOrNull?.takeIf { it.isNotEmpty() }

    private fun JsonObject.requiredLong(key: String): Long =
        this[key]?.jsonPrimitive?.longOrNull
            ?: throw AgUiParseException("Missing required integer field: $key")

    private fun JsonObject.flexibleTimestamp(): Long =
        flexibleTimestampOrNull() ?: throw AgUiParseException("Missing required timestamp")

    private fun JsonObject.flexibleTimestampOrNull(): Long? {
        this["timestamp"]?.jsonPrimitive?.longOrNull?.let { return it }
        for (key in listOf("ts", "at", "capturedAt")) {
            val prim = this[key]?.takeIf { it !is JsonNull }?.jsonPrimitive ?: continue
            prim.longOrNull?.let { return it }
            val iso = prim.contentOrNull ?: continue
            runCatching { Instant.parse(iso).toEpochMilli() }.getOrNull()?.let { return it }
        }
        (this["payload"] as? JsonObject)?.let { payload ->
            for (key in listOf("ts", "at", "capturedAt")) {
                val prim = payload[key]?.takeIf { it !is JsonNull }?.jsonPrimitive ?: continue
                prim.longOrNull?.let { return it }
                val iso = prim.contentOrNull ?: continue
                runCatching { Instant.parse(iso).toEpochMilli() }.getOrNull()?.let { return it }
            }
        }
        return null
    }
}
