package com.agentflow.mobile.core.agui

import com.agentflow.mobile.core.model.BotBrowserActivityState
import com.agentflow.mobile.core.model.BotBrowserScreenshot
import com.agentflow.mobile.core.model.BotBrowserStep
import com.agentflow.mobile.core.model.BotBrowserStepKind
import com.agentflow.mobile.core.model.BotBrowserStepStatus
import com.agentflow.mobile.core.model.BotBrowserWallAlert
import com.agentflow.mobile.core.model.BotBrowserWallKind
import java.time.Instant
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull

object BotBrowserEventMapper {
    const val ACTIVITY_STEP = "BOT_BROWSER_STEP"
    const val ACTIVITY_SCREENSHOT = "BOT_BROWSER_SCREENSHOT"
    const val ACTIVITY_WALL = "BOT_BROWSER_WALL"

    const val EVENT_STEP = "bot.browser.step"
    const val EVENT_SCREENSHOT = "bot.browser.screenshot"
    const val EVENT_WALL = "bot.browser.wall"
    const val EVENT_WALL_RESOLVED = "bot.browser.wall_resolved"

    fun parseStep(obj: JsonObject, fallbackTimestamp: Long): AgUiEvent.BotBrowserStepEvent {
        val botId = obj.str("botId") ?: throw AgUiParseException("Missing required field: botId")
        val stepId = obj.str("stepId") ?: throw AgUiParseException("Missing required field: stepId")
        val atMs = obj.epochMs("at") ?: fallbackTimestamp
        val step = BotBrowserStep(
            stepId = stepId,
            kind = BotBrowserStepKind.fromWire(obj.str("kind")),
            url = obj.str("url").orEmpty(),
            origin = obj.str("origin").orEmpty(),
            title = obj.str("title"),
            status = BotBrowserStepStatus.fromWire(obj.str("status")),
            summary = obj.str("summary"),
            artifactId = obj.str("artifactId"),
            wallKind = obj.str("wallKind")?.let(BotBrowserWallKind::fromWire),
            atEpochMs = atMs,
        )
        return AgUiEvent.BotBrowserStepEvent(
            botId = botId,
            runId = obj.str("runId"),
            step = step,
            timestamp = fallbackTimestamp,
        )
    }

    fun parseScreenshot(obj: JsonObject, fallbackTimestamp: Long): AgUiEvent.BotBrowserScreenshotEvent {
        val botId = obj.str("botId") ?: throw AgUiParseException("Missing required field: botId")
        val artifactId = obj.str("artifactId") ?: throw AgUiParseException("Missing required field: artifactId")
        val capturedAtMs = obj.epochMs("capturedAt") ?: fallbackTimestamp
        val screenshot = BotBrowserScreenshot(
            artifactId = artifactId,
            url = obj.str("url").orEmpty(),
            origin = obj.str("origin").orEmpty(),
            width = obj["width"]?.jsonPrimitive?.intOrNull ?: 0,
            height = obj["height"]?.jsonPrimitive?.intOrNull ?: 0,
            redacted = obj["redacted"]?.jsonPrimitive?.booleanOrNull ?: false,
            capturedAtEpochMs = capturedAtMs,
        )
        return AgUiEvent.BotBrowserScreenshotEvent(
            botId = botId,
            runId = obj.str("runId"),
            screenshot = screenshot,
            timestamp = fallbackTimestamp,
        )
    }

    fun parseWall(obj: JsonObject, fallbackTimestamp: Long): AgUiEvent.BotBrowserWallEvent {
        val botId = obj.str("botId") ?: throw AgUiParseException("Missing required field: botId")
        val atMs = obj.epochMs("at") ?: fallbackTimestamp
        val wall = BotBrowserWallAlert(
            botId = botId,
            runId = obj.str("runId"),
            wallKind = BotBrowserWallKind.fromWire(obj.str("wallKind")),
            url = obj.str("url").orEmpty(),
            origin = obj.str("origin").orEmpty(),
            siteEtld1 = obj.str("siteEtld1").orEmpty(),
            signal = obj.str("signal").orEmpty(),
            artifactId = obj.str("artifactId"),
            message = obj.str("message") ?: BotBrowserWallAlert.HEADLINE_KO,
            atEpochMs = atMs,
        )
        return AgUiEvent.BotBrowserWallEvent(wall = wall, timestamp = fallbackTimestamp)
    }

    fun parseWallResolved(obj: JsonObject, fallbackTimestamp: Long): AgUiEvent.BotBrowserWallResolvedEvent {
        val botId = obj.str("botId") ?: throw AgUiParseException("Missing required field: botId")
        return AgUiEvent.BotBrowserWallResolvedEvent(
            botId = botId,
            runId = obj.str("runId"),
            timestamp = fallbackTimestamp,
        )
    }

    fun parseResolvedRunId(obj: JsonObject): String =
        obj.str("runId") ?: throw AgUiParseException("Missing required field: runId")

    private fun JsonObject.str(key: String): String? =
        this[key]?.takeIf { it !is JsonNull }?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotEmpty() }

    private fun JsonObject.epochMs(key: String): Long? {
        val prim = this[key]?.takeIf { it !is JsonNull }?.jsonPrimitive ?: return null
        prim.longOrNull?.let { return it }
        val iso = prim.contentOrNull ?: return null
        return runCatching { Instant.parse(iso).toEpochMilli() }.getOrNull()
    }
}

object BotBrowserActivityReducer {
    fun reduceStep(
        state: BotBrowserActivityState,
        event: AgUiEvent.BotBrowserStepEvent,
    ): BotBrowserActivityState {
        val step = event.step
        val existingIdx = state.steps.indexOfFirst { it.stepId == step.stepId }
        val nextSteps = if (existingIdx >= 0) {
            state.steps.toMutableList().apply { this[existingIdx] = step }.toImmutableList()
        } else {
            (state.steps + step).toImmutableList()
        }
        val extractSummary = step.summary?.takeIf { it.isNotBlank() }
        val nextExtracts = if (
            step.kind == BotBrowserStepKind.EXTRACT &&
            step.status == BotBrowserStepStatus.SUCCEEDED &&
            extractSummary != null &&
            extractSummary !in state.untrustedExtracts
        ) {
            (state.untrustedExtracts + extractSummary).toImmutableList()
        } else {
            state.untrustedExtracts
        }
        val nextWall = if (step.status == BotBrowserStepStatus.BLOCKED_WALL && step.wallKind != null) {
            state.activeWall ?: BotBrowserWallAlert(
                botId = event.botId,
                runId = event.runId,
                wallKind = step.wallKind!!,
                url = step.url,
                origin = step.origin,
                siteEtld1 = step.origin.substringAfter("://").substringBefore(":"),
                signal = step.summary.orEmpty(),
                artifactId = step.artifactId,
                message = step.summary ?: BotBrowserWallAlert.HEADLINE_KO,
                atEpochMs = step.atEpochMs,
            )
        } else if (
            step.status == BotBrowserStepStatus.SUCCEEDED &&
            wallMatchesEvent(state.activeWall, event.botId, event.runId)
        ) {
            null
        } else {
            state.activeWall
        }
        return state.copy(
            botId = event.botId,
            runId = event.runId ?: state.runId,
            currentUrl = step.url.takeIf { it.isNotBlank() } ?: state.currentUrl,
            verifiedOrigin = step.origin.takeIf { it.isNotBlank() } ?: state.verifiedOrigin,
            pageTitle = step.title?.takeIf { it.isNotBlank() } ?: state.pageTitle,
            steps = nextSteps,
            untrustedExtracts = nextExtracts,
            activeWall = nextWall,
            updatedAtEpochMs = maxOf(state.updatedAtEpochMs, event.timestamp),
        )
    }

    fun reduceScreenshot(
        state: BotBrowserActivityState,
        event: AgUiEvent.BotBrowserScreenshotEvent,
    ): BotBrowserActivityState {
        val shot = event.screenshot
        return state.copy(
            botId = event.botId,
            runId = event.runId ?: state.runId,
            currentUrl = shot.url.takeIf { it.isNotBlank() } ?: state.currentUrl,
            verifiedOrigin = shot.origin.takeIf { it.isNotBlank() } ?: state.verifiedOrigin,
            latestScreenshot = shot,
            updatedAtEpochMs = maxOf(state.updatedAtEpochMs, event.timestamp),
        )
    }

    fun reduceWall(
        state: BotBrowserActivityState,
        event: AgUiEvent.BotBrowserWallEvent,
    ): BotBrowserActivityState {
        val wall = event.wall
        return state.copy(
            botId = wall.botId,
            runId = wall.runId ?: state.runId,
            currentUrl = wall.url.takeIf { it.isNotBlank() } ?: state.currentUrl,
            verifiedOrigin = wall.origin.takeIf { it.isNotBlank() } ?: state.verifiedOrigin,
            activeWall = wall,
            updatedAtEpochMs = maxOf(state.updatedAtEpochMs, event.timestamp),
        )
    }

    fun reduceWallResolved(
        state: BotBrowserActivityState,
        event: AgUiEvent.BotBrowserWallResolvedEvent,
    ): BotBrowserActivityState {
        val nextWall = if (wallMatchesEvent(state.activeWall, event.botId, event.runId)) {
            null
        } else {
            state.activeWall
        }
        return state.copy(
            botId = state.botId.ifBlank { event.botId },
            runId = state.runId ?: event.runId,
            activeWall = nextWall,
            updatedAtEpochMs = maxOf(state.updatedAtEpochMs, event.timestamp),
        )
    }

    fun reduceWallResolved(
        state: BotBrowserActivityState,
        runId: String,
        timestamp: Long,
    ): BotBrowserActivityState {
        val wall = state.activeWall ?: return state
        if (wall.runId != null && wall.runId != runId) return state
        return state.copy(
            activeWall = null,
            updatedAtEpochMs = maxOf(state.updatedAtEpochMs, timestamp),
        )
    }

    private fun wallMatchesEvent(
        wall: BotBrowserWallAlert?,
        botId: String,
        runId: String?,
    ): Boolean {
        if (wall == null || wall.botId != botId) return false
        return wall.runId == null || runId == null || wall.runId == runId
    }
}
