package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

object LiveSurfaceConstants {
    const val HEADER_LEN: Int = 36
    const val HEADER_VERSION: Int = 1
    const val MAX_FRAME_BYTES: Int = 8 * 1024 * 1024
    const val MAX_TEXT_BYTES: Int = 4_096
    const val TICKET_SCOPE: String = "live_surface"
    const val WS_PATH: String = "/ws/live-surface"
    const val CAPABILITY_SURFACE: String = "live.surface"
    const val CAPABILITY_ANDROID: String = "live.android"
    const val CAPABILITY_IOS: String = "live.ios"
    const val CAPABILITY_CHROME: String = "live.chrome"
    const val CAPABILITY_REMOTE_CONTROL: String = "live.remote_control"
    const val VIEWER_MODE: String = "mobile_single"
    const val MAX_FPS: Int = 15
    const val ERROR_SENSITIVE_SCREEN: String = "sensitive_screen_redacted"
    const val ERROR_STALE_CONTROL_EPOCH: String = "stale_control_epoch"
    const val ERROR_CONTROL_NOT_HELD: String = "control_not_held"
    const val ERROR_DEVICE_LOCKED: String = "device_locked"
    const val ERROR_FORBIDDEN: String = "forbidden"
}

enum class LiveSurfaceKind(val wire: String) {
    ANDROID("android"),
    IOS("ios"),
    CHROME("chrome"),
    UNKNOWN("unknown"),
    ;

    companion object {
        fun fromWire(raw: String?): LiveSurfaceKind =
            entries.firstOrNull { it.wire == raw?.trim()?.lowercase() } ?: UNKNOWN
    }
}

enum class LiveSurfaceState(val wire: String) {
    STARTING("starting"),
    LIVE("live"),
    PAUSED("paused"),
    RECONNECTING("reconnecting"),
    ENDED("ended"),
    ERROR("error"),
    UNKNOWN("unknown"),
    ;

    companion object {
        fun fromWire(raw: String?): LiveSurfaceState =
            entries.firstOrNull { it.wire == raw?.trim()?.lowercase() } ?: UNKNOWN
    }
}

enum class LiveSurfaceControlOwner(val wire: String) {
    NONE("none"),
    AGENT("agent"),
    USER("user"),
    UNKNOWN("unknown"),
    ;

    companion object {
        fun fromWire(raw: String?): LiveSurfaceControlOwner =
            entries.firstOrNull { it.wire == raw?.trim()?.lowercase() } ?: UNKNOWN
    }
}

enum class LiveSurfaceFrameCodec(val byteValue: Byte, val wire: String) {
    JPEG(1, "jpeg"),
    PNG(2, "png"),
    ;

    companion object {
        fun fromByte(value: Byte): LiveSurfaceFrameCodec? =
            entries.firstOrNull { it.byteValue == value }
    }
}

enum class LiveSurfaceKey(val wire: String) {
    HOME("home"),
    BACK("back"),
    ENTER("enter"),
}

@Immutable
data class LiveSurfaceActionCapabilities(
    val tap: Boolean = false,
    val swipe: Boolean = false,
    val unicodeText: Boolean = false,
    val home: Boolean = false,
    val back: Boolean = false,
    val enter: Boolean = false,
)

@Immutable
data class LiveSurfaceGeometry(
    val width: Int,
    val height: Int,
    val rotationDeg: Int,
) {
    val isValid: Boolean
        get() = width > 0 && height > 0 && rotationDeg in VALID_ROTATIONS

    val aspectRatio: Float
        get() = if (width > 0 && height > 0) width.toFloat() / height.toFloat() else 9f / 19.5f

    companion object {
        val VALID_ROTATIONS: Set<Int> = setOf(0, 90, 180, 270)
    }
}

@Immutable
data class LiveSurfaceSummary(
    val surfaceId: String,
    val sessionId: String,
    val kind: LiveSurfaceKind,
    val state: LiveSurfaceState,
    val displayName: String,
    val subtitle: String? = null,
    val actions: LiveSurfaceActionCapabilities = LiveSurfaceActionCapabilities(),
    val controlEpoch: Long = 0L,
    val controlOwner: LiveSurfaceControlOwner = LiveSurfaceControlOwner.NONE,
    val controlOwnerLabel: String? = null,
    val canControl: Boolean = false,
    val geometry: LiveSurfaceGeometry? = null,
    val lastFrameAt: String? = null,
    val activeViewers: Int = 0,
    val generation: Long = 0L,
    val reasonCode: String? = null,
    val message: String? = null,
) {
    val shutdownTargetId: String?
        get() = when (kind) {
            LiveSurfaceKind.ANDROID -> displayName.takeIf { it.startsWith("emulator-") }
            LiveSurfaceKind.IOS -> displayName.takeIf { IOS_UDID_REGEX.matches(it) }
            LiveSurfaceKind.CHROME, LiveSurfaceKind.UNKNOWN -> null
        }

    fun canSendControlInput(
        isReadOnly: Boolean,
        isConnected: Boolean,
        holdsLocalControlLease: Boolean,
    ): Boolean =
        !isReadOnly &&
            state == LiveSurfaceState.LIVE &&
            canControl &&
            controlOwner == LiveSurfaceControlOwner.USER &&
            holdsLocalControlLease &&
            isConnected &&
            controlEpoch > 0L
}

@Immutable
data class LiveSurfaceTicket(
    val surfaceId: String,
    val ticket: String,
    val wsPath: String,
    val expiresAt: String,
    val ttlSecs: Long,
    val ticketScope: String,
    val canControl: Boolean,
)

@Immutable
data class LiveSurfaceFrameHeader(
    val version: Int,
    val codec: LiveSurfaceFrameCodec,
    val rotationDeg: Int,
    val generation: Long,
    val frameSeq: Long,
    val timestampMs: Long,
    val width: Int,
    val height: Int,
)

class LiveSurfaceFrame(
    val header: LiveSurfaceFrameHeader,
    val payload: ByteArray,
)

sealed interface LiveSurfaceInputAction {
    data class Tap(val x: Double, val y: Double) : LiveSurfaceInputAction
    data class Swipe(
        val startX: Double,
        val startY: Double,
        val endX: Double,
        val endY: Double,
        val durationMs: Int,
    ) : LiveSurfaceInputAction
    data class Text(val text: String, val composing: Boolean = false) : LiveSurfaceInputAction
    data class Key(val key: LiveSurfaceKey) : LiveSurfaceInputAction
}

fun validateNormalizedPoint(x: Double, y: Double): Boolean =
    x.isFinite() && y.isFinite() && x in 0.0..1.0 && y in 0.0..1.0

fun validateLiveSurfaceText(text: String, isComposing: Boolean): String? {
    if (isComposing) return "한글 조합이 끝난 뒤에 입력해 주세요."
    if (text.isBlank()) return "넣을 글을 먼저 적어 주세요."
    if (text.encodeToByteArray().size > LiveSurfaceConstants.MAX_TEXT_BYTES) {
        return "글자는 최대 4096바이트까지 보낼 수 있어요."
    }
    return null
}

fun decodeLiveSurfaceFrame(bytes: ByteArray): LiveSurfaceFrame? {
    if (bytes.size < LiveSurfaceConstants.HEADER_LEN) return null
    val payloadSize = bytes.size - LiveSurfaceConstants.HEADER_LEN
    if (payloadSize <= 0 || payloadSize > LiveSurfaceConstants.MAX_FRAME_BYTES) return null
    if (bytes[0] != 'A'.code.toByte() ||
        bytes[1] != 'F'.code.toByte() ||
        bytes[2] != 'L'.code.toByte() ||
        bytes[3] != 'S'.code.toByte()
    ) {
        return null
    }
    val version = bytes[4].toInt() and 0xFF
    if (version != LiveSurfaceConstants.HEADER_VERSION) return null
    val codec = LiveSurfaceFrameCodec.fromByte(bytes[5]) ?: return null
    val rotationDeg = readUInt16Be(bytes, 6)
    if (rotationDeg !in LiveSurfaceGeometry.VALID_ROTATIONS) return null
    val generation = readInt64Be(bytes, 8)
    val frameSeq = readInt64Be(bytes, 16)
    val timestampMs = readInt64Be(bytes, 24)
    val width = readUInt16Be(bytes, 32)
    val height = readUInt16Be(bytes, 34)
    if (width <= 0 || height <= 0) return null
    val payload = if (payloadSize == 0) ByteArray(0) else bytes.copyOfRange(LiveSurfaceConstants.HEADER_LEN, bytes.size)
    return LiveSurfaceFrame(
        header = LiveSurfaceFrameHeader(
            version = version,
            codec = codec,
            rotationDeg = rotationDeg,
            generation = generation,
            frameSeq = frameSeq,
            timestampMs = timestampMs,
            width = width,
            height = height,
        ),
        payload = payload,
    )
}

fun formatLiveSurfaceDisplayName(raw: String?, fallback: String = "실행 화면"): String {
    val clean = raw?.trim().orEmpty()
    val stripped = if (clean.startsWith("avd:")) clean.removePrefix("avd:").trim() else clean
    return stripped.ifEmpty { fallback }
}

fun formatLiveSurfaceChipLabel(
    surfaces: List<LiveSurfaceSummary>,
    activeSurface: LiveSurfaceSummary?,
    reconnecting: Boolean,
    disconnected: Boolean,
): String {
    val label = formatLiveSurfaceDisplayName(activeSurface?.displayName ?: surfaces.firstOrNull()?.displayName)
    return when {
        reconnecting -> "다시 연결하는 중 · $label"
        disconnected -> "실행 화면 끊김 · $label"
        surfaces.size > 1 -> "실행 화면 ${surfaces.size}개 열림"
        else -> "실행 화면 열림 · $label"
    }
}

private val IOS_UDID_REGEX = Regex("^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$")

fun formatLiveSurfaceTime(raw: String?): String? {
    val clean = raw?.trim()?.takeIf { it.isNotEmpty() } ?: return null
    return runCatching {
        val instant = java.time.Instant.parse(clean)
        val formatter = java.time.format.DateTimeFormatter.ofPattern("HH:mm:ss")
            .withZone(java.time.ZoneId.systemDefault())
        formatter.format(instant)
    }.getOrElse { clean }
}

private fun readUInt16Be(bytes: ByteArray, offset: Int): Int =
    ((bytes[offset].toInt() and 0xFF) shl 8) or (bytes[offset + 1].toInt() and 0xFF)

private fun readInt64Be(bytes: ByteArray, offset: Int): Long {
    var result = 0L
    for (i in 0 until 8) {
        result = (result shl 8) or (bytes[offset + i].toLong() and 0xFFL)
    }
    return result
}
