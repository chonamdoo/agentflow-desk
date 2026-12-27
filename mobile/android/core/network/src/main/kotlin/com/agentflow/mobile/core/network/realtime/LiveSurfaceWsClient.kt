package com.agentflow.mobile.core.network.realtime

import com.agentflow.mobile.core.model.LiveSurfaceActionCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceConstants
import com.agentflow.mobile.core.model.LiveSurfaceControlOwner
import com.agentflow.mobile.core.model.LiveSurfaceFrame
import com.agentflow.mobile.core.model.LiveSurfaceGeometry
import com.agentflow.mobile.core.model.LiveSurfaceInputAction
import com.agentflow.mobile.core.model.LiveSurfaceState
import com.agentflow.mobile.core.model.LiveSurfaceTicket
import com.agentflow.mobile.core.model.decodeLiveSurfaceFrame
import com.agentflow.mobile.core.model.validateNormalizedPoint
import java.net.URLEncoder
import java.nio.charset.StandardCharsets
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString

sealed interface LiveSurfaceServerEvent {
    data class Ready(
        val surfaceId: String,
        val state: LiveSurfaceState,
        val generation: Long,
        val controlEpoch: Long,
        val controlOwner: LiveSurfaceControlOwner,
        val canControl: Boolean,
        val actions: LiveSurfaceActionCapabilities? = null,
        val geometry: LiveSurfaceGeometry?,
    ) : LiveSurfaceServerEvent

    data class StateChanged(
        val surfaceId: String,
        val state: LiveSurfaceState,
        val generation: Long,
        val lastFrameAt: String?,
        val reasonCode: String?,
        val message: String?,
    ) : LiveSurfaceServerEvent

    data class ControlChanged(
        val surfaceId: String,
        val controlEpoch: Long,
        val controlOwner: LiveSurfaceControlOwner,
        val controlOwnerLabel: String?,
        val canControl: Boolean,
    ) : LiveSurfaceServerEvent

    data class GeometryChanged(
        val surfaceId: String,
        val generation: Long,
        val geometry: LiveSurfaceGeometry,
    ) : LiveSurfaceServerEvent

    data class InputAck(
        val inputId: String,
        val controlEpoch: Long,
        val accepted: Boolean,
    ) : LiveSurfaceServerEvent

    data class ErrorEvent(
        val code: String,
        val message: String,
        val retryable: Boolean,
    ) : LiveSurfaceServerEvent

    data class Ended(
        val surfaceId: String,
        val reasonCode: String?,
        val message: String?,
    ) : LiveSurfaceServerEvent
}

interface LiveSurfaceStreamListener {
    fun onOpen()
    fun onEvent(event: LiveSurfaceServerEvent)
    fun onFrame(frame: LiveSurfaceFrame)
    fun onClosed(reason: String?)
    fun onFailure(error: Throwable)
}

interface LiveSurfaceStreamHandle {
    fun claimControl(expectedEpoch: Long): Boolean
    fun releaseControl(controlEpoch: Long): Boolean
    fun sendInput(controlEpoch: Long, action: LiveSurfaceInputAction): String?
    fun pause(reason: String = "backgrounded"): Boolean
    fun resume(): Boolean
    fun sendFrameAck(generation: Long, frameSeq: Long): Boolean
    fun close(reason: String = "user_closed")
}

class LiveSurfaceWsClient(
    private val socketFactory: WebSocket.Factory,
    private val json: Json = Json { ignoreUnknownKeys = true },
) {
    constructor(httpClient: OkHttpClient) : this(socketFactory = httpClient)

    fun connect(
        baseUrl: String,
        ticket: LiveSurfaceTicket,
        listener: LiveSurfaceStreamListener,
        autoAckFrames: Boolean = true,
    ): LiveSurfaceStreamHandle {
        val url = buildWsUrl(baseUrl, ticket)
        val request = Request.Builder().url(url).build()
        val closed = AtomicBoolean(false)
        val socket = socketFactory.newWebSocket(
            request,
            object : WebSocketListener() {
                override fun onOpen(webSocket: WebSocket, response: Response) {
                    val hello = buildJsonObject {
                        put("type", "hello")
                        put("surfaceId", ticket.surfaceId)
                        put("viewerMode", LiveSurfaceConstants.VIEWER_MODE)
                        put("maxFps", LiveSurfaceConstants.MAX_FPS)
                    }
                    webSocket.send(hello.toString())
                    val watch = buildJsonObject {
                        put("type", "watch")
                        put("surfaceId", ticket.surfaceId)
                    }
                    webSocket.send(watch.toString())
                    listener.onOpen()
                }

                override fun onMessage(webSocket: WebSocket, text: String) {
                    val event = parseServerEvent(text, json) ?: return
                    listener.onEvent(event)
                }

                override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
                    val frame = decodeLiveSurfaceFrame(bytes.toByteArray()) ?: return
                    listener.onFrame(frame)
                    if (autoAckFrames) {
                        val ack = buildJsonObject {
                            put("type", "frame.ack")
                            put("generation", frame.header.generation)
                            put("frameSeq", frame.header.frameSeq)
                            put("droppedSinceLast", 0)
                        }
                        webSocket.send(ack.toString())
                    }
                }

                override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                    if (closed.compareAndSet(false, true)) {
                        webSocket.close(code, reason)
                        listener.onClosed(reason.ifBlank { null })
                    }
                }

                override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                    if (closed.compareAndSet(false, true)) {
                        listener.onClosed(reason.ifBlank { null })
                    }
                }

                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                    if (closed.compareAndSet(false, true)) {
                        listener.onFailure(t)
                    }
                }
            },
        )
        return object : LiveSurfaceStreamHandle {
            override fun claimControl(expectedEpoch: Long): Boolean {
                if (closed.get()) return false
                val msg = buildJsonObject {
                    put("type", "control.claim")
                    put("requestId", "req-${UUID.randomUUID()}")
                    put("expectedEpoch", expectedEpoch)
                }
                return socket.send(msg.toString())
            }

            override fun releaseControl(controlEpoch: Long): Boolean {
                if (closed.get()) return false
                val msg = buildJsonObject {
                    put("type", "control.release")
                    put("controlEpoch", controlEpoch)
                }
                return socket.send(msg.toString())
            }

            override fun sendInput(controlEpoch: Long, action: LiveSurfaceInputAction): String? {
                if (closed.get() || controlEpoch <= 0L) return null
                val actionJson = encodeInputAction(action) ?: return null
                val inputId = "inp-${UUID.randomUUID()}"
                val msg = buildJsonObject {
                    put("type", "input")
                    put("inputId", inputId)
                    put("controlEpoch", controlEpoch)
                    if (action is LiveSurfaceInputAction.Text) {
                        put("isComposing", action.composing)
                    }
                    put("action", actionJson)
                }
                return if (socket.send(msg.toString())) inputId else null
            }

            override fun pause(reason: String): Boolean {
                if (closed.get()) return false
                val msg = buildJsonObject {
                    put("type", "pause")
                    put("reason", reason)
                }
                return socket.send(msg.toString())
            }

            override fun resume(): Boolean {
                if (closed.get()) return false
                val msg = buildJsonObject {
                    put("type", "resume")
                }
                return socket.send(msg.toString())
            }

            override fun sendFrameAck(generation: Long, frameSeq: Long): Boolean {
                if (closed.get()) return false
                val ack = buildJsonObject {
                    put("type", "frame.ack")
                    put("generation", generation)
                    put("frameSeq", frameSeq)
                    put("droppedSinceLast", 0)
                }
                return socket.send(ack.toString())
            }

            override fun close(reason: String) {
                if (closed.compareAndSet(false, true)) {
                    val closeMsg = buildJsonObject {
                        put("type", "close")
                        put("reason", reason)
                    }
                    socket.send(closeMsg.toString())
                    socket.close(1000, reason)
                }
            }
        }
    }

    internal fun buildWsUrl(baseUrl: String, ticket: LiveSurfaceTicket): String {
        val trimmed = baseUrl.trim().trimEnd('/')
        val wsBase = when {
            trimmed.startsWith("https://") -> "wss://${trimmed.removePrefix("https://")}"
            trimmed.startsWith("http://") -> "ws://${trimmed.removePrefix("http://")}"
            else -> trimmed
        }
        val encodedSurface = URLEncoder.encode(ticket.surfaceId, StandardCharsets.UTF_8.name())
        val encodedTicket = URLEncoder.encode(ticket.ticket, StandardCharsets.UTF_8.name())
        return "$wsBase${LiveSurfaceConstants.WS_PATH}?surfaceId=$encodedSurface&ticket=$encodedTicket"
    }

    fun encodeInputAction(action: LiveSurfaceInputAction): JsonObject? {
        return when (action) {
            is LiveSurfaceInputAction.Tap -> {
                if (!validateNormalizedPoint(action.x, action.y)) return null
                buildJsonObject {
                    put("kind", "tap")
                    put(
                        "point",
                        buildJsonObject {
                            put("x", action.x)
                            put("y", action.y)
                        },
                    )
                }
            }
            is LiveSurfaceInputAction.Swipe -> {
                if (!validateNormalizedPoint(action.startX, action.startY) ||
                    !validateNormalizedPoint(action.endX, action.endY)
                ) {
                    return null
                }
                buildJsonObject {
                    put("kind", "swipe")
                    put(
                        "start",
                        buildJsonObject {
                            put("x", action.startX)
                            put("y", action.startY)
                        },
                    )
                    put(
                        "end",
                        buildJsonObject {
                            put("x", action.endX)
                            put("y", action.endY)
                        },
                    )
                    put("durationMs", action.durationMs.coerceIn(1, 5_000))
                }
            }
            is LiveSurfaceInputAction.Text -> {
                if (action.composing || action.text.encodeToByteArray().size > LiveSurfaceConstants.MAX_TEXT_BYTES) {
                    return null
                }
                buildJsonObject {
                    put("kind", "text")
                    put("text", action.text)
                    put("composing", false)
                }
            }
            is LiveSurfaceInputAction.Key -> buildJsonObject {
                put("kind", "key")
                put("key", action.key.wire)
            }
        }
    }
}

fun parseServerEvent(raw: String, json: Json): LiveSurfaceServerEvent? {
    val obj = runCatching { json.parseToJsonElement(raw) as? JsonObject }.getOrNull() ?: return null
    return when (obj.str("type")) {
        "ready" -> LiveSurfaceServerEvent.Ready(
            surfaceId = obj.str("surfaceId").orEmpty(),
            state = LiveSurfaceState.fromWire(obj.str("state")),
            generation = obj.long("generation") ?: 0L,
            controlEpoch = obj.long("controlEpoch") ?: 0L,
            controlOwner = LiveSurfaceControlOwner.fromWire(obj.str("controlOwner")),
            canControl = obj.bool("canControl") ?: false,
            actions = (obj["actions"] as? JsonObject)?.let(::parseActions),
            geometry = (obj["geometry"] as? JsonObject)?.let(::parseGeometry),
        )
        "state" -> LiveSurfaceServerEvent.StateChanged(
            surfaceId = obj.str("surfaceId").orEmpty(),
            state = LiveSurfaceState.fromWire(obj.str("state")),
            generation = obj.long("generation") ?: 0L,
            lastFrameAt = obj.str("lastFrameAt"),
            reasonCode = obj.str("reasonCode"),
            message = obj.str("message"),
        )
        "control.changed" -> LiveSurfaceServerEvent.ControlChanged(
            surfaceId = obj.str("surfaceId").orEmpty(),
            controlEpoch = obj.long("controlEpoch") ?: 0L,
            controlOwner = LiveSurfaceControlOwner.fromWire(obj.str("controlOwner")),
            controlOwnerLabel = obj.str("controlOwnerLabel"),
            canControl = obj.bool("canControl") ?: false,
        )
        "geometry" -> {
            val geom = (obj["geometry"] as? JsonObject)?.let(::parseGeometry) ?: return null
            LiveSurfaceServerEvent.GeometryChanged(
                surfaceId = obj.str("surfaceId").orEmpty(),
                generation = obj.long("generation") ?: 0L,
                geometry = geom,
            )
        }
        "input.ack" -> LiveSurfaceServerEvent.InputAck(
            inputId = obj.str("inputId").orEmpty(),
            controlEpoch = obj.long("controlEpoch") ?: 0L,
            accepted = obj.bool("accepted") ?: false,
        )
        "error" -> LiveSurfaceServerEvent.ErrorEvent(
            code = obj.str("code").orEmpty(),
            message = obj.str("message").orEmpty(),
            retryable = obj.bool("retryable") ?: false,
        )
        "ended" -> LiveSurfaceServerEvent.Ended(
            surfaceId = obj.str("surfaceId").orEmpty(),
            reasonCode = obj.str("reasonCode"),
            message = obj.str("message"),
        )
        else -> null
    }
}

private fun parseActions(obj: JsonObject): LiveSurfaceActionCapabilities =
    LiveSurfaceActionCapabilities(
        tap = obj.bool("tap") ?: false,
        swipe = obj.bool("swipe") ?: false,
        unicodeText = obj.bool("unicodeText") ?: false,
        home = obj.bool("home") ?: false,
        back = obj.bool("back") ?: false,
        enter = obj.bool("enter") ?: false,
    )

private fun parseGeometry(obj: JsonObject): LiveSurfaceGeometry? {
    val width = obj.int("width") ?: return null
    val height = obj.int("height") ?: return null
    val rotation = obj.int("rotationDeg") ?: 0
    val geom = LiveSurfaceGeometry(width, height, rotation)
    return geom.takeIf { it.isValid }
}

private fun JsonObject.str(key: String): String? =
    (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content

private fun JsonObject.bool(key: String): Boolean? =
    (this[key] as? JsonPrimitive)?.booleanOrNull

private fun JsonObject.int(key: String): Int? =
    (this[key] as? JsonPrimitive)?.intOrNull

private fun JsonObject.long(key: String): Long? =
    (this[key] as? JsonPrimitive)?.longOrNull
