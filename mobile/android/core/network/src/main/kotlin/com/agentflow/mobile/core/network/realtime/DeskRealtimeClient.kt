package com.agentflow.mobile.core.network.realtime

import com.agentflow.mobile.core.agui.AgUiEventParser
import com.agentflow.mobile.core.agui.AgUiReconnectPolicy
import com.agentflow.mobile.core.model.BotToolActivity
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.RoomMessage
import com.agentflow.mobile.core.model.RoomProgressState
import com.agentflow.mobile.core.model.SecretRequestStatus
import com.agentflow.mobile.core.model.SecurityWarningText
import com.agentflow.mobile.core.model.SessionContextHandoffParser
import com.agentflow.mobile.core.model.SubagentJsonParser
import com.agentflow.mobile.core.model.TailscaleHostValidator
import com.agentflow.mobile.core.network.dto.BotToolEventListSerializer
import com.agentflow.mobile.core.network.dto.HostResourcesRealtimeParser
import com.agentflow.mobile.core.network.dto.TaggedHostReconnectEvent
import com.agentflow.mobile.core.network.dto.TaggedHostResourcesEvent
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.core.network.interceptor.RealtimeConnectionIdStore
import com.agentflow.mobile.core.network.remote.RemoteContinuityLifecycleListener
import com.agentflow.mobile.core.network.remote.RemoteNetworkLifecycleKind
import java.time.Instant
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlin.random.Random
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.buffer
import kotlinx.coroutines.flow.channelFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.selects.select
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
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener

object DeskRealtimeEventParser {
    private val json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    }

    fun parseFrame(
        rawJson: String,
        fallbackNowMs: Long = System.currentTimeMillis(),
    ): List<DeskRealtimeEvent> {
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

    internal data class ResyncSignal(
        val reason: String,
        val resumeSeq: Long?,
        val timestampEpochMs: Long,
    )

    data class HelloFrame(
        val seq: Long,
        val connectionId: String?,
    )

    fun parseHello(rawJson: String): HelloFrame? {
        val root = runCatching { json.parseToJsonElement(rawJson).jsonObject }.getOrNull() ?: return null
        if (root.optionalString("type") != "hello") return null
        val seq = root["seq"]?.takeIf { it !is JsonNull }?.jsonPrimitive?.longOrNull ?: 0L
        val rawConnectionId = (root["connectionId"] as? JsonPrimitive)
            ?.takeIf { it !is JsonNull && it.isString }
            ?.contentOrNull
        val connectionId = RealtimeConnectionIdStore.sanitizeConnectionId(rawConnectionId)
        return HelloFrame(
            seq = seq,
            connectionId = connectionId,
        )
    }

    fun parseHelloSeq(rawJson: String): Long? = parseHello(rawJson)?.seq

    internal fun parseResync(
        rawJson: String,
        fallbackNowMs: Long = System.currentTimeMillis(),
    ): ResyncSignal? {
        val root = runCatching { json.parseToJsonElement(rawJson).jsonObject }.getOrNull() ?: return null
        val type = root.optionalString("type")
        if (type != "resync" && type != "resync_required") return null
        val reason = root.optionalString("reason") ?: type
        val resumeSeq = root.optionalLong("headSeq") ?: root.optionalLong("seq")
        return ResyncSignal(
            reason = reason,
            resumeSeq = resumeSeq,
            timestampEpochMs = parseTimestampMs(root, root) ?: fallbackNowMs,
        )
    }

    internal fun parseMaxEventSeq(rawJson: String): Long? {
        val root = runCatching { json.parseToJsonElement(rawJson).jsonObject }.getOrNull() ?: return null
        val frameType = root.optionalString("type") ?: return null
        if (frameType == "events") {
            val array = root["events"] as? JsonArray ?: return null
            var maxSeq: Long? = null
            for (elem in array) {
                val obj = elem as? JsonObject ?: continue
                val seq = obj["seq"]?.takeIf { it !is JsonNull }?.jsonPrimitive?.longOrNull ?: continue
                if (maxSeq == null || seq > maxSeq) {
                    maxSeq = seq
                }
            }
            return maxSeq
        }
        return root["seq"]?.takeIf { it !is JsonNull }?.jsonPrimitive?.longOrNull
    }

    private fun parseSingleEvent(
        obj: JsonObject,
        fallbackNowMs: Long,
    ): DeskRealtimeEvent? {
        val type = obj.optionalString("type") ?: return null
        val payload = (obj["payload"] as? JsonObject) ?: obj
        val timestampMs = parseTimestampMs(obj, payload) ?: fallbackNowMs
        val envelopeSessionId = obj.optionalString("sessionId")
        parseReportedTodoEvent(type, payload, envelopeSessionId, timestampMs)?.let { return it }
        parseFollowupsEvent(type, payload, envelopeSessionId, timestampMs)?.let { return it }

        return when (type) {
            "agent.turn.progress" -> DeskRealtimeEvent.AgentTurnProgress(
                sessionId = payload.optionalString("sessionId") ?: envelopeSessionId.orEmpty(),
                turnId = payload.optionalString("turnId").orEmpty(),
                label = payload.optionalString("label").orEmpty(),
                phase = payload.optionalString("phase").orEmpty(),
                heartbeat = payload.optionalBoolean("heartbeat") ?: true,
                hasOutput = payload.optionalBoolean("hasOutput") ?: false,
                timestampEpochMs = timestampMs,
            )

            "agent.turn.completed", "agent.turn.failed", "agent.turn.cancelled" -> {
                val turnObj = payload["turn"] as? JsonObject
                DeskRealtimeEvent.AgentTurnTerminal(
                    sessionId = payload.optionalString("sessionId")
                        ?: turnObj?.optionalString("sessionId")
                        ?: envelopeSessionId.orEmpty(),
                    turnId = payload.optionalString("turnId")
                        ?: turnObj?.optionalString("id").orEmpty(),
                    status = type.substringAfterLast('.'),
                    timestampEpochMs = timestampMs,
                )
            }

            "agent.item.started", "agent.item.updated" -> {
                val itemObj = payload["item"] as? JsonObject
                val kind = itemObj?.optionalString("kind")?.lowercase().orEmpty()
                val sessionId = payload.optionalString("sessionId") ?: envelopeSessionId.orEmpty()
                if (itemObj == null || sessionId.isEmpty()) {
                    null
                } else if (kind == "user_question" || kind == "completion_check") {
                    DeskRealtimeEvent.SessionUpdated(
                        sessionId = sessionId,
                        status = null,
                        timestampEpochMs = timestampMs,
                    )
                } else if (kind != "subagent") {
                    null
                } else {
                    val parentThreadId = payload.optionalString("threadId").orEmpty()
                    val parsed = SubagentJsonParser.parseSubagentItem(
                        obj = itemObj,
                        sessionId = sessionId,
                        parentThreadId = parentThreadId,
                        position = payload.optionalInt("position") ?: 0,
                        createdAtEpochMs = timestampMs,
                        updatedAtEpochMs = timestampMs,
                        allowControlId = true,
                    )
                    parsed?.let {
                        DeskRealtimeEvent.SubagentItemUpdated(
                            sessionId = sessionId,
                            eventType = type,
                            item = it,
                            timestampEpochMs = timestampMs,
                        )
                    }
                }
            }

            "agent.item.completed" -> {
                val itemObj = payload["item"] as? JsonObject
                val kind = itemObj?.optionalString("kind")?.lowercase().orEmpty()
                val sessionId = payload.optionalString("sessionId") ?: envelopeSessionId.orEmpty()
                if (sessionId.isEmpty()) {
                    null
                } else if (itemObj != null && kind == "subagent") {
                    val parentThreadId = payload.optionalString("threadId").orEmpty()
                    val parsed = SubagentJsonParser.parseSubagentItem(
                        obj = itemObj,
                        sessionId = sessionId,
                        parentThreadId = parentThreadId,
                        position = payload.optionalInt("position") ?: 0,
                        createdAtEpochMs = timestampMs,
                        updatedAtEpochMs = timestampMs,
                        allowControlId = false,
                    )
                    parsed?.let {
                        DeskRealtimeEvent.SubagentItemUpdated(
                            sessionId = sessionId,
                            eventType = type,
                            item = it,
                            timestampEpochMs = timestampMs,
                        )
                    }
                } else if (kind !in setOf("assistant_message", "agent_message", "user_message", "error", "user_question", "completion_check", "notice")) {
                    null
                } else {
                    DeskRealtimeEvent.SessionUpdated(
                        sessionId = sessionId,
                        status = null,
                        timestampEpochMs = timestampMs,
                    )
                }
            }

            "session.request.responded" -> {
                val sessionId = payload.optionalString("sessionId")
                    ?: envelopeSessionId.orEmpty()
                if (sessionId.isEmpty()) {
                    null
                } else {
                    DeskRealtimeEvent.SessionUpdated(
                        sessionId = sessionId,
                        status = null,
                        timestampEpochMs = timestampMs,
                    )
                }
            }

            "session.deleted" -> {
                val sessionObj = payload["session"] as? JsonObject
                val sessionId = payload.optionalString("sessionId")
                    ?: sessionObj?.optionalString("id")
                    ?: envelopeSessionId.orEmpty()
                if (sessionId.isEmpty()) {
                    null
                } else {
                    DeskRealtimeEvent.SessionDeleted(
                        sessionId = sessionId,
                        projectId = payload.optionalString("projectId") ?: sessionObj?.optionalString("projectId"),
                        timestampEpochMs = timestampMs,
                    )
                }
            }

            "session.updated" -> {
                val sessionObj = payload["session"] as? JsonObject
                val sessionId = sessionObj?.optionalString("id")
                    ?: payload.optionalString("sessionId")
                    ?: envelopeSessionId.orEmpty()
                if (sessionId.isEmpty()) {
                    null
                } else {
                    val hasPinnedField = sessionObj != null && (sessionObj.containsKey("pinnedAt") || sessionObj.containsKey("pinned_at"))
                    val hasArchivedField = sessionObj != null && (sessionObj.containsKey("archivedAt") || sessionObj.containsKey("archived_at"))
                    val pinnedAt = sessionObj?.optionalString("pinnedAt") ?: sessionObj?.optionalString("pinned_at")
                    val archivedAt = sessionObj?.optionalString("archivedAt") ?: sessionObj?.optionalString("archived_at")
                    val matchedSessionObj = sessionObj?.takeIf { (it.optionalString("id") ?: sessionId) == sessionId }
                    val eventProvider = matchedSessionObj?.optionalString("provider")
                    val hasAccountIdField = matchedSessionObj?.containsKey("accountId") == true
                    val eventAccountId = matchedSessionObj?.optionalString("accountId")
                    val eventAccountMissing = matchedSessionObj?.let {
                        !hasAccountIdField || it["accountId"] is JsonNull
                    } == true
                    val eventHostLoginInUse = eventAccountMissing &&
                        eventProvider != null &&
                        matchedSessionObj.strictTrueBoolean("hostLoginInUse")
                    val eventContextHandoff = matchedSessionObj?.get("contextHandoff")
                        ?.let(SessionContextHandoffParser::parseJson)
                    DeskRealtimeEvent.SessionUpdated(
                        sessionId = sessionId,
                        status = sessionObj?.optionalString("status") ?: payload.optionalString("status"),
                        timestampEpochMs = timestampMs,
                        effectiveAutonomy = sessionObj?.optionalString("effectiveAutonomy"),
                        autonomy = sessionObj?.optionalString("autonomy"),
                        pinnedAt = pinnedAt?.trim()?.takeIf { it.isNotEmpty() },
                        archivedAt = archivedAt?.trim()?.takeIf { it.isNotEmpty() },
                        hasSessionPatch = hasPinnedField || hasArchivedField,
                        hasPinnedField = hasPinnedField,
                        hasArchivedField = hasArchivedField,
                        provider = eventProvider,
                        accountId = eventAccountId,
                        hasAccountIdField = hasAccountIdField,
                        hostLoginInUse = eventHostLoginInUse,
                        contextHandoff = eventContextHandoff,
                    )
                }
            }

            "session.work_items.updated" -> {
                val sessionId = payload.optionalString("sessionId")
                    ?: envelopeSessionId.orEmpty()
                if (sessionId.isEmpty()) {
                    null
                } else {
                    DeskRealtimeEvent.SessionWorkItemsUpdated(
                        sessionId = sessionId,
                        timestampEpochMs = timestampMs,
                    )
                }
            }

            "session.tool_approval.requested", "session.tool_approval.resolved" ->
                (payload.optionalString("sessionId") ?: envelopeSessionId)?.let {
                    DeskRealtimeEvent.SessionToolApprovalsChanged(
                        sessionId = it,
                        timestampEpochMs = timestampMs,
                        approvalId = payload.optionalString("approvalId"),
                        eventType = type,
                        securityWarning = SecurityWarningText.normalizePlainText(payload.optionalString("securityWarning")),
                    )
                }

            "session.secret_request.updated" -> {
                val sessionId = payload.optionalString("sessionId") ?: envelopeSessionId ?: return null
                val requestId = payload.optionalString("requestId") ?: return null
                val status = SecretRequestStatus.fromWire(payload.optionalString("status")) ?: return null
                DeskRealtimeEvent.SessionSecretRequestUpdated(sessionId, requestId, status, timestampMs)
            }

            "bot.approval.created",
            "bot.approval.approved",
            "bot.approval.denied",
            "bot.approval.consumed",
            -> DeskRealtimeEvent.BotApprovalsChanged(timestampMs)

            "bot.page_updated" -> {
                val botId = payload.optionalString("botId") ?: return null
                val pageId = payload.optionalString("pageId") ?: return null
                DeskRealtimeEvent.BotPageUpdated(botId, pageId, timestampMs)
            }

            "artifact.created" -> {
                val artifactObj = payload["artifact"] as? JsonObject
                val artifactId = artifactObj?.optionalString("id")
                    ?: payload.optionalString("artifactId")
                    ?: payload.optionalString("id")
                    ?: return null
                val projectId = artifactObj?.optionalString("projectId")
                    ?: payload.optionalString("projectId")
                val sessionId = artifactObj?.optionalString("sessionId")
                    ?: payload.optionalString("sessionId")
                    ?: envelopeSessionId
                DeskRealtimeEvent.ArtifactCreated(
                    artifactId = artifactId,
                    projectId = projectId,
                    sessionId = sessionId,
                    timestampEpochMs = timestampMs,
                )
            }

            "session_schedules" -> DeskRealtimeEvent.SessionSchedulesUpdated(
                projectId = payload.optionalString("projectId"),
                sessionId = payload.optionalString("sessionId") ?: envelopeSessionId,
                action = payload.optionalString("action").orEmpty(),
                revision = payload.optionalString("revision"),
                timestampEpochMs = timestampMs,
            )

            "session_agents" -> {
                val sid = payload.optionalString("sessionId") ?: envelopeSessionId
                if (sid.isNullOrBlank()) {
                    null
                } else {
                    DeskRealtimeEvent.SessionAgentsUpdated(
                        action = payload.optionalString("action"),
                        projectId = payload.optionalString("projectId"),
                        sessionId = sid,
                        revision = payload.optionalString("revision"),
                        at = payload.optionalString("at"),
                        timestampEpochMs = timestampMs,
                    )
                }
            }

            "bot.chat.progress" -> DeskRealtimeEvent.BotChatProgress(
                botId = payload.optionalString("botId").orEmpty(),
                conversationId = payload.optionalString("conversationId").orEmpty(),
                messageId = payload.optionalString("messageId").orEmpty(),
                phase = payload.optionalString("phase").orEmpty(),
                label = payload.optionalString("label").orEmpty(),
                heartbeat = payload.optionalBoolean("heartbeat") ?: true,
                hasOutput = payload.optionalBoolean("hasOutput") ?: false,
                timestampEpochMs = timestampMs,
            )

            "bot.chat.message" -> AgUiEventParser.parseChatTerminal(payload, timestampMs)

            "room.message" -> {
                val roomId = payload.optionalString("roomId") ?: return null
                val messageObj = (payload["message"] as? JsonObject) ?: payload
                val message = parseRoomMessage(messageObj, roomId, timestampMs) ?: return null
                DeskRealtimeEvent.RoomMessageReceived(
                    roomId = roomId,
                    chainId = payload.optionalString("chainId"),
                    state = payload.optionalString("state"),
                    turnSeq = payload.optionalInt("turnSeq"),
                    message = message,
                    timestampEpochMs = timestampMs,
                )
            }

            "room.updated" -> {
                val roomId = payload.optionalString("roomId") ?: return null
                val membersArray = payload["members"] as? JsonArray
                val members = membersArray?.mapNotNull { memberElem ->
                    when (memberElem) {
                        is JsonPrimitive -> memberElem.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
                        is JsonObject -> memberElem.optionalString("botId")
                        else -> null
                    }
                }
                DeskRealtimeEvent.RoomUpdated(
                    roomId = roomId,
                    name = payload.optionalString("name"),
                    mode = payload.optionalString("mode"),
                    state = payload.optionalString("state"),
                    turnOwner = payload.optionalString("turnOwner"),
                    turnSeq = payload.optionalInt("turnSeq"),
                    hopCount = payload.optionalInt("hopCount") ?: payload.optionalInt("hops"),
                    maxHops = payload.optionalInt("maxHops"),
                    activeChainId = payload.optionalString("activeChainId"),
                    haltReason = payload.optionalString("haltReason") ?: payload.optionalString("haltedReason"),
                    members = members,
                    timestampEpochMs = timestampMs,
                )
            }

            "room.completed", "room.chain_completed" -> {
                val roomId = payload.optionalString("roomId") ?: return null
                DeskRealtimeEvent.RoomCompleted(
                    roomId = roomId,
                    chainId = payload.optionalString("chainId"),
                    state = payload.optionalString("state") ?: "COMPLETED",
                    turnSeq = payload.optionalInt("turnSeq"),
                    hopCount = payload.optionalInt("hopCount") ?: payload.optionalInt("hops"),
                    timestampEpochMs = timestampMs,
                )
            }

            "room.halted", "room.halted_loop", "room.halted_budget" -> {
                val roomId = payload.optionalString("roomId") ?: return null
                val defaultState = when (type) {
                    "room.halted_loop" -> "HALTED_LOOP"
                    "room.halted_budget" -> "HALTED_BUDGET"
                    else -> "HALTED"
                }
                DeskRealtimeEvent.RoomHalted(
                    roomId = roomId,
                    chainId = payload.optionalString("chainId"),
                    state = payload.optionalString("state") ?: defaultState,
                    reason = payload.optionalString("haltReason")
                        ?: payload.optionalString("reason")
                        ?: payload.optionalString("haltedReason"),
                    timestampEpochMs = timestampMs,
                )
            }

            "room.progress" -> {
                val roomId = payload.optionalString("roomId") ?: return null
                val botId = payload.optionalString("botId").orEmpty()
                val progress = RoomProgressState(
                    roomId = roomId,
                    chainId = payload.optionalString("chainId"),
                    botId = botId,
                    displayName = payload.optionalString("displayName") ?: botId,
                    provider = payload.optionalString("provider"),
                    model = payload.optionalString("model"),
                    hop = payload.optionalInt("hop") ?: 0,
                    maxHops = payload.optionalInt("maxHops") ?: 0,
                    phase = payload.optionalString("phase").orEmpty(),
                    label = payload.optionalString("label").orEmpty(),
                    heartbeat = payload.optionalBoolean("heartbeat") ?: true,
                    hasOutput = payload.optionalBoolean("hasOutput") ?: false,
                    updatedAtEpochMs = timestampMs,
                )
                DeskRealtimeEvent.RoomProgressReceived(
                    progress = progress,
                    timestampEpochMs = timestampMs,
                )
            }

            "bots.estop.updated" -> (payload.optionalBoolean("estop") ?: payload.optionalBoolean("active"))
                ?.let { DeskRealtimeEvent.EstopChanged(it, timestampMs) }

            "swarm_batch" -> DeskRealtimeEvent.SwarmBatchUpdated(
                action = payload.optionalString("action"),
                projectId = payload.optionalString("projectId"),
                batchId = payload.optionalString("batchId"),
                planSha = payload.optionalString("planSha"),
                state = payload.optionalString("state"),
                timestampEpochMs = timestampMs,
            )

            "work_tasks" -> DeskRealtimeEvent.WorkTasksUpdated(
                action = payload.optionalString("action"),
                projectId = payload.optionalString("projectId"),
                sessionId = payload.optionalString("sessionId") ?: envelopeSessionId,
                revision = payload.optionalString("revision"),
                at = payload.optionalString("at"),
                timestampEpochMs = timestampMs,
            )

            "personal_assist.style_changed" -> DeskRealtimeEvent.PersonalStyleChanged(timestampMs)

            "personal_assist.access_revoked" -> DeskRealtimeEvent.PersonalAccessRevoked(timestampMs)

            "personal_assist.capability_changed" -> DeskRealtimeEvent.PersonalCapabilityChanged(timestampMs)

            "provider.failover" -> {
                val fromObj = payload["from"] as? JsonObject
                val toObj = payload["to"] as? JsonObject
                DeskRealtimeEvent.ProviderFailover(
                    scope = payload.optionalString("scope").orEmpty(),
                    reason = payload.optionalString("reason").orEmpty(),
                    fromProvider = fromObj?.optionalString("provider").orEmpty(),
                    fromAccountLabel = fromObj?.optionalString("accountLabel")
                        ?: fromObj?.optionalString("accountId"),
                    toProvider = toObj?.optionalString("provider").orEmpty().takeIf { toObj != null },
                    toAccountLabel = toObj?.optionalString("accountLabel")
                        ?: toObj?.optionalString("accountId"),
                    resetsAt = payload.optionalString("resetsAt"),
                    targetId = payload.optionalString("targetId").orEmpty(),
                    projectId = payload.optionalString("projectId"),
                    title = payload.optionalString("title"),
                    body = payload.optionalString("body"),
                    timestampEpochMs = timestampMs,
                )
            }

            "provider.limit_reached" -> DeskRealtimeEvent.ProviderLimitReached(
                sessionId = payload.optionalString("sessionId") ?: envelopeSessionId.orEmpty(),
                projectId = payload.optionalString("projectId"),
                provider = payload.optionalString("provider").orEmpty(),
                model = payload.optionalString("model"),
                accountId = payload.optionalString("accountId"),
                accountLabel = payload.optionalString("accountLabel"),
                resetsAt = payload.optionalString("resetsAt"),
                allBackupsLimited = payload.optionalBoolean("allBackupsLimited") ?: false,
                recommendedBackupAccountId = payload.optionalString("recommendedBackupAccountId"),
                recommendedBackupAccountLabel = payload.optionalString("recommendedBackupAccountLabel"),
                message = payload.optionalString("message").orEmpty(),
                lastPrompt = payload.optionalString("lastPrompt"),
                timestampEpochMs = timestampMs,
            )

            "inbox.created", "inbox.updated", "inbox.retried" -> {
                val itemObj = payload["item"] as? JsonObject
                DeskRealtimeEvent.InboxChanged(
                    id = payload.optionalString("id") ?: itemObj?.optionalString("id"),
                    status = payload.optionalString("status") ?: itemObj?.optionalString("status"),
                    eventType = type,
                    timestampEpochMs = timestampMs,
                )
            }

            "bot.memory.changed", "bot.memory.forgotten", "bot.memory.expired" -> {
                val botId = payload.optionalString("botId") ?: return null
                DeskRealtimeEvent.BotMemoryChanged(
                    botId = botId,
                    noteId = payload.optionalString("noteId"),
                    eventType = type,
                    timestampEpochMs = timestampMs,
                )
            }

            "schedule.updated" -> DeskRealtimeEvent.ScheduleUpdated(
                action = payload.optionalString("action"),
                botId = payload.optionalString("botId"),
                routineId = payload.optionalString("routineId"),
                automationId = payload.optionalString("automationId"),
                timestampEpochMs = timestampMs,
            )

            "project.updated" -> {
                val projectObj = payload["project"] as? JsonObject
                DeskRealtimeEvent.ProjectUpdated(
                    projectId = projectObj?.optionalString("id") ?: payload.optionalString("projectId"),
                    timestampEpochMs = timestampMs,
                )
            }

            "settings.updated" -> DeskRealtimeEvent.SettingsUpdated(timestampEpochMs = timestampMs)

            "providers.updated" -> DeskRealtimeEvent.ProvidersUpdated(
                reason = payload.optionalString("reason"),
                timestampEpochMs = timestampMs,
            )

            "session.created",
            "session.archived",
            "session.finished",
            "session.failed",
            "session.needs_input",
            "session.todo_plan.changed",
            "session.pr_feedback",
            "message.queued",
            "message.dequeued",
            "message.edited",
            "agent.turn.started",
            "conflict.resolved",
            "checkpoint.created",
            -> {
                val sessionObj = payload["session"] as? JsonObject
                DeskRealtimeEvent.SessionLifecycleChanged(
                    sessionId = sessionObj?.optionalString("id")
                        ?: payload.optionalString("sessionId")
                        ?: envelopeSessionId.orEmpty(),
                    projectId = payload.optionalString("projectId") ?: sessionObj?.optionalString("projectId"),
                    eventType = type,
                    status = sessionObj?.optionalString("status") ?: payload.optionalString("status"),
                    timestampEpochMs = timestampMs,
                    approvalId = payload.optionalString("approvalId"),
                    securityWarning = SecurityWarningText.normalizePlainText(payload.optionalString("securityWarning")),
                )
            }

            "bot.created",
            "bot.updated",
            -> {
                val botObj = payload["bot"] as? JsonObject
                DeskRealtimeEvent.BotUpdated(
                    botId = botObj?.optionalString("botId")
                        ?: botObj?.optionalString("id")
                        ?: payload.optionalString("botId"),
                    eventType = type,
                    timestampEpochMs = timestampMs,
                )
            }

            "projects.reordered",
            "project.created",
            "project.archived",
            "project.removed",
            "project.github_disconnected",
            "github.updated",
            "git.updated",
            -> {
                val projectObj = payload["project"] as? JsonObject
                DeskRealtimeEvent.WorkspaceDomainUpdated(
                    eventType = type,
                    projectId = projectObj?.optionalString("id") ?: payload.optionalString("projectId"),
                    sessionId = payload.optionalString("sessionId") ?: envelopeSessionId,
                    timestampEpochMs = timestampMs,
                )
            }

            else -> when {
                type.startsWith("session.queue.") -> DeskRealtimeEvent.SessionLifecycleChanged(
                    sessionId = payload.optionalString("sessionId") ?: envelopeSessionId.orEmpty(),
                    projectId = payload.optionalString("projectId"),
                    eventType = type,
                    status = payload.optionalString("status"),
                    timestampEpochMs = timestampMs,
                )
                type.startsWith("bot.run.") -> {
                    val botObj = payload["bot"] as? JsonObject
                    DeskRealtimeEvent.BotUpdated(
                        botId = botObj?.optionalString("botId")
                            ?: botObj?.optionalString("id")
                            ?: payload.optionalString("botId"),
                        eventType = type,
                        timestampEpochMs = timestampMs,
                    )
                }
                type.startsWith("af.delegation.") ||
                    type.startsWith("issue.") ||
                    type.startsWith("pr.") ||
                    type.startsWith("qa.") ||
                    type.startsWith("factory.") -> DeskRealtimeEvent.WorkspaceDomainUpdated(
                    eventType = type,
                    projectId = payload.optionalString("projectId"),
                    sessionId = payload.optionalString("sessionId") ?: envelopeSessionId,
                    timestampEpochMs = timestampMs,
                )
                type.startsWith("bot.dashboard.") -> {
                    val botId = payload.optionalString("botId") ?: return null
                    DeskRealtimeEvent.BotDashboardChanged(
                        botId = botId,
                        eventType = type,
                        timestampEpochMs = timestampMs,
                    )
                }
                type.startsWith("bot.routine.") -> DeskRealtimeEvent.BotRoutineChanged(
                    botId = payload.optionalString("botId"),
                    routineId = payload.optionalString("routineId"),
                    eventType = type,
                    timestampEpochMs = timestampMs,
                )
                type.startsWith("automation.") -> DeskRealtimeEvent.AutomationChanged(
                    automationId = payload.optionalString("automationId"),
                    botId = payload.optionalString("botId"),
                    projectId = payload.optionalString("projectId"),
                    eventType = type,
                    timestampEpochMs = timestampMs,
                )
                type.startsWith("workflow.") -> DeskRealtimeEvent.WorkflowChanged(
                    botId = payload.optionalString("botId"),
                    workflowId = payload.optionalString("workflowId"),
                    workflowRunId = payload.optionalString("workflowRunId"),
                    eventType = type,
                    timestampEpochMs = timestampMs,
                )
                else -> null
            }
        }
    }

    internal fun parseRoomMessage(
        obj: JsonObject,
        fallbackRoomId: String,
        fallbackTimestampMs: Long,
    ): RoomMessage? {
        val id = obj.optionalString("messageId")
            ?: obj.optionalString("msgId")
            ?: return null
        val rawOrigin = obj.optionalString("senderRole") ?: obj.optionalString("originClass") ?: "assistant"
        val normalizedRole = normalizeSenderRole(rawOrigin)
        val rawSenderBotId = obj.optionalString("senderBotId")
            ?: if (normalizedRole == "user" || normalizedRole == "system") {
                null
            } else {
                obj.optionalString("authorRef")?.takeUnless {
                    it.equals("owner", ignoreCase = true) ||
                        it.equals("user", ignoreCase = true) ||
                        it.equals("system", ignoreCase = true)
                }
            }
        val content = obj.optionalString("content") ?: obj.optionalString("bodyText").orEmpty()
        val rawCreatedAt = obj["createdAt"]?.takeIf { it !is JsonNull }?.jsonPrimitive?.longOrNull
        val createdAtMs = when {
            rawCreatedAt != null && rawCreatedAt in 1..99_999_999_999L -> rawCreatedAt * 1000L
            rawCreatedAt != null && rawCreatedAt > 0L -> rawCreatedAt
            else -> fallbackTimestampMs
        }
        val toolEvents = BotToolActivity.normalizeAll(
            primary = BotToolEventListSerializer.decodeFromElement(obj["toolEvents"]).map { it.toActivityInput() },
            fallback = BotToolEventListSerializer.decodeFromElement(obj["toolCalls"]).map { it.toActivityInput() },
        )
        return RoomMessage(
            messageId = id,
            roomId = obj.optionalString("roomId") ?: fallbackRoomId,
            senderRole = normalizedRole,
            senderBotId = rawSenderBotId,
            content = content,
            hop = obj.optionalInt("hop") ?: 0,
            turnSeq = obj.optionalInt("turnSeq") ?: obj.optionalInt("seqOrder") ?: 0,
            handoffTo = obj.optionalString("handoffTo"),
            handoffSummary = obj.optionalString("handoffSummary"),
            inRoomHandoff = obj.optionalBoolean("inRoomHandoff") ?: false,
            qaRequestId = obj.optionalString("qaRequestId"),
            provider = obj.optionalString("provider"),
            model = obj.optionalString("model"),
            status = obj.optionalString("status") ?: "done",
            createdAtEpochMs = createdAtMs,
            toolEvents = toolEvents,
            contentRevision = obj["contentRevision"]?.takeIf { it !is JsonNull }?.jsonPrimitive?.longOrNull,
            durationMs = obj["durationMs"]?.takeIf { it !is JsonNull }?.jsonPrimitive?.longOrNull
                ?: obj["elapsedMs"]?.takeIf { it !is JsonNull }?.jsonPrimitive?.longOrNull,
            seqOrder = obj.optionalInt("seqOrder"),
        )
    }

    private fun normalizeSenderRole(raw: String): String = when (raw.trim().lowercase()) {
        "user", "owner" -> "user"
        "system" -> "system"
        "assistant", "bot" -> "assistant"
        else -> raw.trim().lowercase().ifEmpty { "assistant" }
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

    private fun JsonObject.optionalLong(key: String): Long? =
        this[key]?.takeIf { it !is JsonNull }?.jsonPrimitive?.longOrNull

    private fun JsonObject.optionalInt(key: String): Int? =
        this[key]?.takeIf { it !is JsonNull }?.jsonPrimitive?.intOrNull

    private fun JsonObject.optionalBoolean(key: String): Boolean? =
        this[key]?.takeIf { it !is JsonNull }?.jsonPrimitive?.booleanOrNull

    private fun JsonObject.strictTrueBoolean(key: String): Boolean {
        val primitive = this[key] as? JsonPrimitive ?: return false
        return !primitive.isString && primitive.booleanOrNull == true
    }
}

class DeskRealtimeClient(
    private val httpClient: OkHttpClient,
    private val connectionIdStore: RealtimeConnectionIdStore? = null,
    private val initialReconnectDelayMs: Long = 1_000L,
    private val maxReconnectDelayMs: Long = 15_000L,
    private val jitterRandom: () -> Double = { Random.nextDouble() },
    private val hubScope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.IO),
    internal val eventBufferCapacity: Int = DEFAULT_EVENT_BUFFER_CAPACITY,
    continuityListener: RemoteContinuityLifecycleListener? = null,
) {
    private val continuityListenerRef = AtomicReference<RemoteContinuityLifecycleListener?>(continuityListener)
    private val hostResourcesBus = MutableSharedFlow<TaggedHostResourcesEvent>(
        extraBufferCapacity = 32,
    )
    private val hostReconnectedBus = MutableSharedFlow<TaggedHostReconnectEvent>(
        extraBufferCapacity = 16,
    )
    private val hubsLock = Any()
    private val hubs = mutableMapOf<SharedStreamKey, SharedWsHub>()

    private data class SharedStreamKey(
        val wsUrl: String,
        val bearerToken: String?,
        val binding: HostBinding?,
    ) {
        override fun toString(): String =
            "SharedStreamKey(wsUrl=$wsUrl, hasToken=${!bearerToken.isNullOrBlank()}, hasBinding=${binding != null})"
    }

    private sealed interface HubSignal {
        data class Event(
            val event: DeskRealtimeEvent,
            val isInitialConnect: Boolean = false,
            val isDisconnect: Boolean = false,
            val rawConnectionId: String? = null,
        ) : HubSignal
        data object Terminated : HubSignal
    }

    private class SharedWsHub(
        val key: SharedStreamKey,
        val baseUrl: String,
        bufferCapacity: Int,
        val continuityListener: RemoteContinuityLifecycleListener?,
    ) {
        val hubOwner = Any()
        val stateLock = Any()
        val events = MutableSharedFlow<HubSignal>(extraBufferCapacity = bufferCapacity.coerceAtLeast(1))
        val terminated = CompletableDeferred<Unit>()
        val isOpenFlow = MutableStateFlow(false)
        var latestConnectionId: String? = null
        var sessionPublisherCount: Int = 0
        val unauthorizedCallbacks = CopyOnWriteArrayList<() -> Unit>()
        val activeSocket = AtomicReference<WebSocket?>(null)
        var refCount: Int = 0
        @Volatile
        var stopped: Boolean = false
        var job: Job? = null
    }

    fun hostResourcesEvents(): SharedFlow<TaggedHostResourcesEvent> = hostResourcesBus.asSharedFlow()

    fun hostReconnectedEvents(): SharedFlow<TaggedHostReconnectEvent> = hostReconnectedBus.asSharedFlow()

    internal fun activeHubCount(): Int = synchronized(hubsLock) { hubs.size }

    fun clearConnectionId() {
        connectionIdStore?.clearAll()
    }

    fun setContinuityListener(listener: RemoteContinuityLifecycleListener?) {
        continuityListenerRef.set(listener)
    }

    fun notifyNetworkChanged(kind: RemoteNetworkLifecycleKind) {
        continuityListenerRef.get()?.onNetworkChanged(kind)
    }

    fun notifyBackgroundReturn() {
        continuityListenerRef.get()?.onBackgroundReturn()
    }

    fun observeEvents(
        baseUrl: String,
        bearerToken: String?,
        binding: HostBinding? = null,
        onUnauthorized: () -> Unit = {},
        allowConnectionId: Boolean = true,
    ): Flow<DeskRealtimeEvent> = observeStream(
        baseUrl = baseUrl,
        bearerToken = bearerToken,
        binding = binding,
        onUnauthorized = onUnauthorized,
        includeConnectionLifecycle = false,
        publishConnectionId = false,
        allowConnectionId = allowConnectionId,
    )

    fun observePersonalEvents(
        baseUrl: String,
        bearerToken: String?,
        binding: HostBinding? = null,
        onUnauthorized: () -> Unit = {},
        allowConnectionId: Boolean = true,
    ): Flow<DeskRealtimeEvent> = observeStream(
        baseUrl = baseUrl,
        bearerToken = bearerToken,
        binding = binding,
        onUnauthorized = onUnauthorized,
        includeConnectionLifecycle = true,
        publishConnectionId = false,
        allowConnectionId = allowConnectionId,
    ).buffer(Channel.UNLIMITED)

    fun observeSessionEvents(
        baseUrl: String,
        bearerToken: String?,
        binding: HostBinding? = null,
        onUnauthorized: () -> Unit = {},
        allowConnectionId: Boolean = true,
    ): Flow<DeskRealtimeEvent> = observeStream(
        baseUrl = baseUrl,
        bearerToken = bearerToken,
        binding = binding,
        onUnauthorized = onUnauthorized,
        includeConnectionLifecycle = true,
        publishConnectionId = true,
        allowConnectionId = allowConnectionId,
    ).buffer(Channel.UNLIMITED)

    private fun acquireHub(
        key: SharedStreamKey,
        baseUrl: String,
    ): SharedWsHub = synchronized(hubsLock) {
        val existing = hubs[key]
        if (existing != null && !existing.stopped) {
            existing.refCount += 1
            return@synchronized existing
        }
        val created = SharedWsHub(
            key = key,
            baseUrl = baseUrl,
            bufferCapacity = eventBufferCapacity,
            continuityListener = continuityListenerRef.get(),
        )
        created.refCount = 1
        hubs[key] = created
        created.job = hubScope.launch {
            runHubLoop(created)
        }
        created
    }

    private fun resetHubConnectionState(hub: SharedWsHub, clearBinding: Boolean = false) {
        synchronized(hub.stateLock) {
            hub.isOpenFlow.value = false
            hub.latestConnectionId = null
            connectionIdStore?.clearForOwner(hub.hubOwner)
            if (clearBinding) {
                connectionIdStore?.clearForBinding(hub.key.binding)
            }
        }
    }

    private fun releaseHub(hub: SharedWsHub) {
        val toCancelJob: Job?
        val toCancelSocket: WebSocket?
        synchronized(hubsLock) {
            hub.refCount = (hub.refCount - 1).coerceAtLeast(0)
            if (hub.refCount > 0 || hub.stopped) {
                return
            }
            hub.stopped = true
            if (hubs[hub.key] === hub) {
                hubs.remove(hub.key)
            }
            toCancelJob = hub.job
            toCancelSocket = hub.activeSocket.getAndSet(null)
        }
        resetHubConnectionState(hub)
        toCancelSocket?.cancel()
        toCancelJob?.cancel()
    }

    private fun markHubStopped(hub: SharedWsHub) {
        synchronized(hubsLock) {
            hub.stopped = true
            if (hubs[hub.key] === hub) {
                hubs.remove(hub.key)
            }
        }
        resetHubConnectionState(hub)
        hub.events.tryEmit(HubSignal.Terminated)
        hub.terminated.complete(Unit)
    }

    private fun observeStream(
        baseUrl: String,
        bearerToken: String?,
        binding: HostBinding?,
        onUnauthorized: () -> Unit,
        includeConnectionLifecycle: Boolean,
        publishConnectionId: Boolean,
        allowConnectionId: Boolean,
    ): Flow<DeskRealtimeEvent> = channelFlow {
        val wsUrl = buildWebSocketUrl(baseUrl) ?: return@channelFlow
        if (!bearerToken.isNullOrBlank() && !TailscaleHostValidator.isSecureForBearer(baseUrl)) {
            return@channelFlow
        }
        val key = SharedStreamKey(
            wsUrl = wsUrl,
            bearerToken = bearerToken,
            binding = binding,
        )
        val isSessionPublisher = publishConnectionId && allowConnectionId
        var hub: SharedWsHub? = null
        var callbackRegistered = false
        var publisherRegistered = false
        var collectorJob: Job? = null
        try {
            val acquired = acquireHub(key = key, baseUrl = baseUrl)
            hub = acquired
            acquired.unauthorizedCallbacks.add(onUnauthorized)
            callbackRegistered = true
            if (isSessionPublisher) {
                synchronized(acquired.stateLock) {
                    acquired.sessionPublisherCount += 1
                    publisherRegistered = true
                    val currentConnId = acquired.latestConnectionId
                    if (currentConnId != null && acquired.isOpenFlow.value && !acquired.stopped) {
                        connectionIdStore?.update(
                            owner = acquired.hubOwner,
                            binding = binding,
                            rawConnectionId = currentConnId,
                        )
                    }
                }
            }
            val emittedInitialOpen = AtomicBoolean(false)
            val sawLifecycleSignal = AtomicBoolean(false)
            val streamDone = CompletableDeferred<Unit>()
            collectorJob = launch(start = CoroutineStart.UNDISPATCHED) {
                acquired.events.collect { signal ->
                    when (signal) {
                        is HubSignal.Terminated -> {
                            streamDone.complete(Unit)
                        }
                        is HubSignal.Event -> {
                            if (signal.isDisconnect) {
                                sawLifecycleSignal.set(true)
                                if (includeConnectionLifecycle) {
                                    trySend(signal.event)
                                }
                            } else if (signal.isInitialConnect) {
                                sawLifecycleSignal.set(true)
                                if (includeConnectionLifecycle && emittedInitialOpen.compareAndSet(false, true)) {
                                    val reconnected = signal.event as DeskRealtimeEvent.Reconnected
                                    val hasConn = isSessionPublisher && signal.rawConnectionId != null
                                    trySend(reconnected.copy(hasConnectionId = hasConn))
                                }
                            } else if (signal.event is DeskRealtimeEvent.Reconnected && !signal.event.sameConnection) {
                                sawLifecycleSignal.set(true)
                                val hasConn = isSessionPublisher && signal.rawConnectionId != null
                                trySend(signal.event.copy(hasConnectionId = hasConn))
                            } else {
                                trySend(signal.event)
                            }
                        }
                    }
                }
            }
            val initialOpenConnId: Pair<Boolean, String?> = synchronized(acquired.stateLock) {
                if (includeConnectionLifecycle && acquired.isOpenFlow.value && !acquired.stopped && !sawLifecycleSignal.get()) {
                    true to acquired.latestConnectionId
                } else {
                    false to null
                }
            }
            if (initialOpenConnId.first && emittedInitialOpen.compareAndSet(false, true)) {
                trySend(
                    DeskRealtimeEvent.Reconnected(
                        reason = "ws_connected",
                        timestampEpochMs = System.currentTimeMillis(),
                        hasConnectionId = isSessionPublisher && initialOpenConnId.second != null,
                    ),
                )
            }
            select {
                streamDone.onAwait { }
                acquired.terminated.onAwait { }
            }
        } finally {
            collectorJob?.cancel()
            val attached = hub
            if (attached != null) {
                if (callbackRegistered) {
                    attached.unauthorizedCallbacks.remove(onUnauthorized)
                }
                if (publisherRegistered) {
                    synchronized(attached.stateLock) {
                        attached.sessionPublisherCount = (attached.sessionPublisherCount - 1).coerceAtLeast(0)
                        if (attached.sessionPublisherCount == 0) {
                            connectionIdStore?.clearForOwner(attached.hubOwner)
                        }
                    }
                }
                releaseHub(attached)
            }
        }
    }

    private suspend fun runHubLoop(hub: SharedWsHub) {
        val baseUrl = hub.baseUrl
        val wsUrl = hub.key.wsUrl
        val bearerToken = hub.key.bearerToken
        val binding = hub.key.binding
        val wsClient = httpClient.newBuilder()
            .readTimeout(0, TimeUnit.MILLISECONDS)
            .pingInterval(20, TimeUnit.SECONDS)
            .build()

        val attempt = AtomicInteger(0)
        val lastSeenSeq = AtomicReference<Long?>(null)
        val hasCompletedHandshake = AtomicBoolean(false)
        val stopReconnect = AtomicBoolean(false)
        try {
            while (hubScope.isActive && !stopReconnect.get() && !hub.stopped) {
                val closedSignal = Channel<Unit>(Channel.CONFLATED)
                val socketClosed = AtomicBoolean(false)
                val requestBuilder = Request.Builder().url(wsUrl)
                if (!bearerToken.isNullOrBlank()) {
                    requestBuilder.header("Authorization", "Bearer $bearerToken")
                }
                if (binding != null) {
                    requestBuilder.tag(HostBinding::class.java, binding)
                }

                val socket = wsClient.newWebSocket(
                    requestBuilder.build(),
                    object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            if (socketClosed.get()) return
                            attempt.set(0)
                        }

                        private fun emitOrForceResync(signal: HubSignal.Event): Boolean {
                            if (hub.events.tryEmit(signal)) {
                                return true
                            }
                            if (socketClosed.compareAndSet(false, true)) {
                                resetHubConnectionState(hub)
                                hub.events.tryEmit(
                                    HubSignal.Event(
                                        event = DeskRealtimeEvent.Disconnected(
                                            reason = "ws_buffer_overflow",
                                            timestampEpochMs = System.currentTimeMillis(),
                                        ),
                                        isDisconnect = true,
                                    ),
                                )
                                closedSignal.trySend(Unit)
                            }
                            return false
                        }

                        override fun onMessage(webSocket: WebSocket, text: String) {
                            if (socketClosed.get()) return
                            val hello = DeskRealtimeEventParser.parseHello(text)
                            if (hello != null) {
                                val aborted = synchronized(hub.stateLock) {
                                    if (socketClosed.get() || hub.stopped) {
                                        hub.latestConnectionId = null
                                        hub.isOpenFlow.value = false
                                        connectionIdStore?.clearForOwner(hub.hubOwner)
                                        true
                                    } else {
                                        hub.latestConnectionId = hello.connectionId
                                        if (hub.sessionPublisherCount > 0) {
                                            connectionIdStore?.update(
                                                owner = hub.hubOwner,
                                                binding = binding,
                                                rawConnectionId = hello.connectionId,
                                            )
                                        }
                                        hub.isOpenFlow.value = true
                                        false
                                    }
                                }
                                if (aborted) return
                                val previousSeq = lastSeenSeq.get()
                                val subscribeFromSeq = if (previousSeq != null && hello.seq >= previousSeq) {
                                    previousSeq
                                } else {
                                    hello.seq
                                }
                                if (previousSeq == null || hello.seq < previousSeq) {
                                    lastSeenSeq.set(hello.seq)
                                }
                                hub.continuityListener?.onRelayConnected(
                                    hostId = baseUrl.trim().trimEnd('/'),
                                )
                                webSocket.send("""{"type":"subscribe","fromSeq":$subscribeFromSeq}""")
                                val hadHandshake = hasCompletedHandshake.getAndSet(true)
                                if (hadHandshake) {
                                    hostReconnectedBus.tryEmit(
                                        TaggedHostReconnectEvent(
                                            baseUrl = baseUrl.trim().trimEnd('/'),
                                            binding = binding,
                                        ),
                                    )
                                }
                                emitOrForceResync(
                                    HubSignal.Event(
                                        event = DeskRealtimeEvent.Reconnected(
                                            reason = if (hadHandshake) "ws_reconnected" else "ws_connected",
                                            timestampEpochMs = System.currentTimeMillis(),
                                            hasConnectionId = hello.connectionId != null,
                                        ),
                                        isInitialConnect = !hadHandshake,
                                        rawConnectionId = hello.connectionId,
                                    ),
                                )
                                return
                            }
                            val resync = DeskRealtimeEventParser.parseResync(text)
                            if (resync != null) {
                                resync.resumeSeq?.let { seq ->
                                    if (resync.reason == "server_restarted") {
                                        lastSeenSeq.set(seq)
                                        hub.continuityListener?.onResyncCursorReset(
                                            hostId = baseUrl.trim().trimEnd('/'),
                                            wsSeq = seq,
                                        )
                                    } else {
                                        lastSeenSeq.updateAndGet { prev -> if (prev == null) seq else maxOf(prev, seq) }
                                    }
                                }
                                hostReconnectedBus.tryEmit(
                                    TaggedHostReconnectEvent(
                                        baseUrl = baseUrl.trim().trimEnd('/'),
                                        binding = binding,
                                    ),
                                )
                                emitOrForceResync(
                                    HubSignal.Event(
                                        event = DeskRealtimeEvent.Reconnected(
                                            reason = resync.reason,
                                            timestampEpochMs = resync.timestampEpochMs,
                                            sameConnection = true,
                                        ),
                                    ),
                                )
                                return
                            }
                            val events = DeskRealtimeEventParser.parseFrame(text)
                            for (event in events) {
                                if (!emitOrForceResync(HubSignal.Event(event = event))) {
                                    return
                                }
                            }
                            DeskRealtimeEventParser.parseMaxEventSeq(text)?.let { seq ->
                                lastSeenSeq.updateAndGet { prev -> if (prev == null) seq else maxOf(prev, seq) }
                                hub.continuityListener?.onReadCursor(
                                    hostId = baseUrl.trim().trimEnd('/'),
                                    wsSeq = seq,
                                )
                            }
                            val normalizedBase = baseUrl.trim().trimEnd('/')
                            val resourceEvents = HostResourcesRealtimeParser.parseFrames(text)
                            resourceEvents.forEach { resourceEvent ->
                                hostResourcesBus.tryEmit(
                                    TaggedHostResourcesEvent(
                                        baseUrl = normalizedBase,
                                        binding = binding,
                                        event = resourceEvent,
                                    ),
                                )
                            }
                        }

                        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                            webSocket.close(code, reason)
                            if (socketClosed.compareAndSet(false, true)) {
                                val authRevoked = isAuthRevokedCloseCode(code)
                                resetHubConnectionState(hub, clearBinding = authRevoked)
                                if (authRevoked) {
                                    stopReconnect.set(true)
                                    hub.continuityListener?.onPermissionRevoked(baseUrl.trim().trimEnd('/'))
                                    hub.unauthorizedCallbacks.forEach { it() }
                                } else {
                                    hub.continuityListener?.onRelayDisconnected(baseUrl.trim().trimEnd('/'))
                                }
                                hub.events.tryEmit(
                                    HubSignal.Event(
                                        event = DeskRealtimeEvent.Disconnected(
                                            reason = "ws_closing",
                                            timestampEpochMs = System.currentTimeMillis(),
                                        ),
                                        isDisconnect = true,
                                    ),
                                )
                                closedSignal.trySend(Unit)
                            }
                        }

                        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                            if (socketClosed.compareAndSet(false, true)) {
                                val authRevoked = isAuthRevokedCloseCode(code)
                                resetHubConnectionState(hub, clearBinding = authRevoked)
                                if (authRevoked) {
                                    stopReconnect.set(true)
                                    hub.continuityListener?.onPermissionRevoked(baseUrl.trim().trimEnd('/'))
                                    hub.unauthorizedCallbacks.forEach { it() }
                                } else {
                                    hub.continuityListener?.onRelayDisconnected(baseUrl.trim().trimEnd('/'))
                                }
                                hub.events.tryEmit(
                                    HubSignal.Event(
                                        event = DeskRealtimeEvent.Disconnected(
                                            reason = "ws_closed",
                                            timestampEpochMs = System.currentTimeMillis(),
                                        ),
                                        isDisconnect = true,
                                    ),
                                )
                                closedSignal.trySend(Unit)
                            }
                        }

                        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                            if (socketClosed.compareAndSet(false, true)) {
                                val is401 = response?.code == 401
                                val is403 = response?.code == 403
                                resetHubConnectionState(hub, clearBinding = is401 || is403)
                                if (is401) {
                                    stopReconnect.set(true)
                                    hub.continuityListener?.onPermissionRevoked(baseUrl.trim().trimEnd('/'))
                                    hub.unauthorizedCallbacks.forEach { it() }
                                } else if (t.message == DynamicHostInterceptor.HOST_BINDING_CHANGED_MESSAGE) {
                                    stopReconnect.set(true)
                                    hub.continuityListener?.onRelayDisconnected(baseUrl.trim().trimEnd('/'))
                                } else {
                                    hub.continuityListener?.onRelayDisconnected(baseUrl.trim().trimEnd('/'))
                                }
                                hub.events.tryEmit(
                                    HubSignal.Event(
                                        event = DeskRealtimeEvent.Disconnected(
                                            reason = "ws_failure",
                                            timestampEpochMs = System.currentTimeMillis(),
                                        ),
                                        isDisconnect = true,
                                    ),
                                )
                                closedSignal.trySend(Unit)
                            }
                        }
                    },
                )
                hub.activeSocket.set(socket)

                try {
                    closedSignal.receive()
                } finally {
                    socketClosed.set(true)
                    hub.activeSocket.compareAndSet(socket, null)
                    resetHubConnectionState(hub)
                    socket.cancel()
                }

                if (stopReconnect.get() || hub.stopped) {
                    break
                }

                val currentAttempt = attempt.getAndIncrement()
                delay(computeReconnectBackoffMs(currentAttempt))
            }
        } finally {
            markHubStopped(hub)
        }
    }

    internal fun computeReconnectBackoffMs(attempt: Int): Long {
        val base = (initialReconnectDelayMs shl attempt.coerceAtMost(4)).coerceAtMost(maxReconnectDelayMs)
        return AgUiReconnectPolicy.applyBackoffJitter(
            baseDelayMs = base,
            maxDelayMs = maxReconnectDelayMs,
            randomUnit = jitterRandom(),
            jitterFraction = RECONNECT_JITTER_FRACTION,
        )
    }

    internal fun isAuthRevokedCloseCode(code: Int): Boolean =
        code == 4401 || code == 4001 || code == 1008

    internal fun buildWebSocketUrl(baseUrl: String): String? {
        val parsed = baseUrl.trim().toHttpUrlOrNull() ?: return null
        val wsHttpUrl = parsed.newBuilder()
            .encodedPath("/ws")
            .query(null)
            .fragment(null)
            .build()
            .toString()
        return when {
            wsHttpUrl.startsWith("https://") -> "wss://" + wsHttpUrl.removePrefix("https://")
            wsHttpUrl.startsWith("http://") -> "ws://" + wsHttpUrl.removePrefix("http://")
            else -> null
        }
    }

    companion object {
        const val RECONNECT_JITTER_FRACTION: Double = 0.2
        const val DEFAULT_EVENT_BUFFER_CAPACITY: Int = 1024
    }
}
