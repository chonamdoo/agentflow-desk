package com.agentflow.mobile.core.agui

import java.time.Instant
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull

class AgUiParseException(message: String) : IllegalArgumentException(message)

object AgUiEventParser {
    private val json = Json { ignoreUnknownKeys = true }

    fun parse(rawJson: String): AgUiEvent {
        val root = runCatching { json.parseToJsonElement(rawJson).jsonObject }.getOrElse {
            throw AgUiParseException("Malformed AG-UI JSON frame")
        }
        val type = root.requiredString("type")
        val timestamp = if (type.startsWith("bot.browser.")) {
            root.flexibleTimestamp()
        } else {
            root.requiredLong("timestamp")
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

            else -> throw AgUiParseException("Unsupported AG-UI event type: $type")
        }
    }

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
        this[key]?.takeIf { it !is JsonNull }?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotEmpty() }

    private fun JsonObject.requiredLong(key: String): Long =
        this[key]?.jsonPrimitive?.longOrNull
            ?: throw AgUiParseException("Missing required integer field: $key")

    private fun JsonObject.flexibleTimestamp(): Long {
        this["timestamp"]?.jsonPrimitive?.longOrNull?.let { return it }
        for (key in listOf("ts", "at", "capturedAt")) {
            val prim = this[key]?.takeIf { it !is JsonNull }?.jsonPrimitive ?: continue
            prim.longOrNull?.let { return it }
            val iso = prim.contentOrNull ?: continue
            runCatching { Instant.parse(iso).toEpochMilli() }.getOrNull()?.let { return it }
        }
        (this["payload"] as? JsonObject)?.let { payload ->
            for (key in listOf("at", "capturedAt")) {
                val prim = payload[key]?.takeIf { it !is JsonNull }?.jsonPrimitive ?: continue
                prim.longOrNull?.let { return it }
                val iso = prim.contentOrNull ?: continue
                runCatching { Instant.parse(iso).toEpochMilli() }.getOrNull()?.let { return it }
            }
        }
        throw AgUiParseException("Missing required timestamp")
    }
}
